import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { before, describe, test } from 'node:test';

import * as glue from '../../../../../web/resources/wasm/messages/doxland_messages.js';

type Row = Record<string, unknown>;

const repo = process.env['DOXLAND_REPO'] ?? resolve(import.meta.dirname, '../../../../..');
const vectors = JSON.parse(readFileSync(resolve(repo, 'docs/vectors/messages-v1.json'), 'utf8')) as Row;

function section(value: unknown): Row {
    return typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Row) : {};
}

function rows(value: unknown): Row[] {
    return Array.isArray(value) ? (value as Row[]) : [];
}

function str(row: Row, key: string): string {
    const value = row[key];
    return typeof value === 'string' ? value : '';
}

function num(row: Row, key: string): number {
    const value = row[key];
    return typeof value === 'number' ? value : -1;
}

function fromHex(text: string): Uint8Array<ArrayBuffer> {
    const out = new Uint8Array(text.length / 2);
    for (let index = 0; index < out.length; index += 1) {
        out[index] = Number.parseInt(text.slice(index * 2, index * 2 + 2), 16);
    }
    return out;
}

function toHex(bytes: Uint8Array): string {
    return Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('');
}

function hex(row: Row, key: string): Uint8Array {
    return fromHex(str(row, key));
}

function code(run: () => unknown): string {
    try {
        run();
        return 'ok';
    } catch (error) {
        return error instanceof Error ? error.message : 'thrown';
    }
}

function members(list: Uint8Array): Uint8Array {
    return glue.group_members_parse(list);
}

const groupLog = section(vectors['group_log']);
const groupEpochs = section(vectors['group_epochs']);
const people = rows(groupLog['people']);
const group = hex(groupLog, 'group');

function personNamed(name: string): Row {
    return people.find((item) => item['name'] === name) ?? {};
}

function identityOf(name: string): glue.Identity {
    const item = personNamed(name);
    const user = hex(item, 'user');
    const plaintext = hex(item, 'plaintext');
    const draft = new glue.IdentityDraft(user, 1, plaintext.slice(0, 32), plaintext.slice(32));
    const view = glue.dxid_parse(draft.dxid(), user);
    draft.free();
    return glue.Identity.open(view, plaintext);
}

function dxidOf(name: string): Uint8Array {
    const item = personNamed(name);
    const plaintext = hex(item, 'plaintext');
    const draft = new glue.IdentityDraft(hex(item, 'user'), 1, plaintext.slice(0, 32), plaintext.slice(32));
    const dxid = draft.dxid();
    draft.free();
    return dxid;
}

function logUntil(epochCount: number, entryCount: number): glue.GroupLog {
    const log = new glue.GroupLog(1, group, group);
    const epochs = rows(groupEpochs['epochs']);
    let next = 0;
    rows(groupLog['log']).slice(0, entryCount).forEach((item, seq) => {
        log.push(hex(item, 'entry'), undefined);
        while (next < epochCount && num(epochs[next] ?? {}, 'log_seq') === seq) {
            const epoch = epochs[next] ?? {};
            log.push_epoch(hex(epoch, 'record'), members(hex(epoch, 'members')));
            next += 1;
        }
    });
    return log;
}

before(() => {
    glue.initSync({ module: readFileSync(resolve(repo, 'web/resources/wasm/messages/doxland_messages_bg.wasm')) });
});

describe('group vectors through the messages wasm module', () => {
    test('signs every group log entry and epoch record byte for byte', () => {
        const log = new glue.GroupLog(1, group, group);
        let prev: Uint8Array = new Uint8Array(32);
        let minute = 0;
        const epochs = rows(groupEpochs['epochs']);
        let next = 0;
        rows(groupLog['log']).forEach((item, seq) => {
            const entry = hex(item, 'entry');
            const action = entry[81] ?? 0;
            minute = new DataView(entry.buffer, entry.byteOffset).getUint32(61);
            const subject = str(item, 'subject');
            const pins = action === 1 || action === 2;
            const signed = identityOf(str(item, 'actor')).group_log_entry(
                group,
                BigInt(seq),
                prev,
                minute,
                action,
                hex(personNamed(subject), 'user'),
                pins ? dxidOf(subject) : undefined,
                entry[166] ?? 0,
            );
            assert.equal(toHex(signed), str(item, 'entry'), `entry ${seq}`);
            log.push(signed, pins ? dxidOf(subject) : undefined);
            assert.equal(toHex(log.head()), str(item, 'hash'));
            prev = fromHex(str(item, 'hash'));
            while (next < epochs.length && num(epochs[next] ?? {}, 'log_seq') === seq) {
                const epoch = epochs[next] ?? {};
                const record = identityOf(str(epoch, 'rotator')).group_epoch(
                    group,
                    1,
                    num(epoch, 'epoch'),
                    hex(epoch, 'gsk'),
                    BigInt(seq),
                    members(hex(epoch, 'members')),
                    num(epoch, 'minute'),
                );
                assert.equal(toHex(record), str(epoch, 'record'));
                assert.equal(toHex(glue.group_kid(hex(epoch, 'gsk'), group, num(epoch, 'epoch'))), str(epoch, 'kid'));
                assert.equal(
                    toHex(glue.group_members_digest(group, num(epoch, 'epoch'), members(hex(epoch, 'members')))),
                    str(epoch, 'members_digest'),
                );
                const view = log.push_epoch(record, members(hex(epoch, 'members')));
                assert.equal(view.epoch(), num(epoch, 'epoch'));
                if (seq === num(groupLog, 'checkpoint_seq')) {
                    assert.equal(toHex(log.checkpoint()), str(groupLog, 'checkpoint'));
                }
                next += 1;
            }
        });
        assert.equal(log.deleted(), true);
        const resumed = glue.GroupLog.resume(hex(groupLog, 'checkpoint'));
        assert.equal(resumed.epoch(), 4);
    });

    test('replays the crew succession and the crew chat epoch', () => {
        const crew = section(groupLog['crew_succession']);
        const chat = new glue.GroupLog(2, hex(crew, 'chat'), hex(crew, 'crew'));
        const entries = rows(crew['log']);
        entries.forEach((item, index) => {
            if (index === entries.length - 1) {
                const mo = rows(crew['people']).find((person) => person['name'] === 'mo') ?? {};
                const successor = chat.successor();
                assert.equal(successor === undefined ? '' : toHex(successor), str(mo, 'user'));
            }
            chat.push(hex(item, 'entry'), undefined);
            assert.equal(toHex(chat.head()), str(item, 'hash'));
        });
        const epoch = section(crew['chat_epoch']);
        const view = chat.push_epoch(hex(epoch, 'record'), members(hex(epoch, 'members')));
        assert.equal(toHex(view.kid()), '00'.repeat(16));
        assert.equal(toHex(chat.checkpoint()), str(crew, 'checkpoint'));
    });

    test('signs, opens and checks group states', () => {
        const epochs = rows(groupEpochs['epochs']);
        const log = logUntil(epochs.length, 8);
        for (const item of rows(vectors['group_state'])) {
            const epoch = num(item, 'epoch');
            const gsk = hex(epochs[epoch - 1] ?? {}, 'gsk');
            const opened = glue.group_state_open(gsk, hex(item, 'dxgs'), group, epoch);
            assert.equal(toHex(opened.content()), str(item, 'content'));
            assert.equal(toHex(opened.signature()), str(item, 'content_sig'));
            assert.equal(opened.name(), str(item, 'name'));
            assert.equal(opened.topic(), str(item, 'topic'));
            log.check_state(opened, 0);
            const editor = people.find((person) => str(person, 'user') === str(item, 'editor')) ?? {};
            const avatar = item['avatar'];
            const signed = identityOf(str(editor, 'name')).sign_group_state(
                group,
                num(item, 'state_version'),
                opened.log_seq(),
                str(item, 'name'),
                str(item, 'topic'),
                typeof avatar === 'string' ? fromHex(avatar) : undefined,
            );
            assert.equal(toHex(signed.content()), str(item, 'content'));
            assert.equal(toHex(signed.signature()), str(item, 'content_sig'));
            const sealed = glue.group_state_seal(gsk, epoch, signed);
            assert.equal(toHex(glue.group_state_open(gsk, sealed, group, epoch).content()), str(item, 'content'));
            assert.equal(glue.group_state_header(sealed).state_version(), num(item, 'state_version'));
        }
    });

    test('builds and opens key shares and invitations', () => {
        const control = section(vectors['group_control']);
        const epochs = rows(groupEpochs['epochs']);
        const ivy = hex(personNamed('ivy'), 'user');
        const hal = hex(personNamed('hal'), 'user');
        for (const item of rows(control['records'])) {
            const plaintext = hex(item, 'plaintext');
            if (item['kind'] === 'key_share') {
                const view = glue.group_key_share_open(plaintext, fromHex('11'.repeat(16)));
                assert.equal(view.parts(), num(item, 'parts'));
                assert.equal(toHex(view.from_user()), toHex(ivy));
                if (num(item, 'parts') === 1) {
                    const built = glue.group_state_key_share(group, 2, ivy, hal, hex(epochs[1] ?? {}, 'gsk'));
                    assert.equal(toHex(built), str(item, 'plaintext'));
                }
            } else {
                const view = glue.group_invitation_open(plaintext);
                assert.equal(toHex(view.to_user()), str(control, 'nia'));
                const rebuilt = glue.group_invitation(view.inviter(), view.to_user(), view.state());
                assert.equal(toHex(rebuilt), str(item, 'plaintext'));
            }
        }
        for (const item of rows(control['framing'])) {
            const parsed = code(() => glue.dxgk_parse(hex(item, 'dxgk')));
            assert.equal(parsed, 'group_header');
        }
    });

    test('opens every Megolm message and checks its commitment', () => {
        const control = section(vectors['group_control']);
        const megolm = section(vectors['megolm']);
        const shares = rows(control['sender_shares']);
        rows(megolm['sessions']).forEach((session, index) => {
            const share = glue.group_key_share_open(hex(shares[index] ?? {}, 'plaintext'), hex(session, 'sender_device'));
            const inbound = share.inbound();
            assert.equal(toHex(inbound.session_id()), str(session, 'session_id'));
            for (const message of rows(session['messages'])) {
                const header = glue.dxgm_parse(hex(message, 'dxgm'));
                assert.equal(header.index(), num(message, 'index'));
                const opened = inbound.decrypt(hex(message, 'dxgm'), hex(message, 'c_f'));
                assert.equal(toHex(opened.record()), str(message, 'record'));
                assert.equal(toHex(opened.fk()), str(message, 'fk'));
                assert.equal(toHex(glue.group_frank(hex(message, 'fk'), hex(message, 'record'))), str(message, 'c_f'));
                assert.equal(glue.group_frank_check(hex(message, 'fk'), hex(message, 'record'), hex(message, 'c_f')), true);
            }
        });
    });

    test('opens group-context Olm copies only in their context', () => {
        const olm = section(vectors['olm']);
        const copies = section(olm['group']);
        const share = section(copies['share']);
        const reply = section(copies['reply']);
        const account = new TextEncoder().encode(str(olm, 'bob_account'));
        const bob = glue.Device.restore(hex(olm, 'bob_user'), hex(olm, 'bob_device'), account);
        const parsed = glue.dxgk_parse(hex(share, 'dxgk'));
        const inbound = bob.inbound_group(hex(olm, 'alice_ik'), parsed.olm());
        assert.equal(toHex(inbound.plaintext()), str(share, 'plaintext'));
        const alice = glue.GroupChannel.restore(new TextEncoder().encode(str(section(copies), 'alice_channel_after_sending')));
        assert.equal(toHex(alice.decrypt(num(reply, 'olm_type'), hex(reply, 'olm'))), str(reply, 'plaintext'));
        const fresh = glue.Device.restore(hex(olm, 'bob_user'), hex(olm, 'bob_device'), account);
        const first = rows(olm['messages'])[0] ?? {};
        assert.equal(code(() => fresh.inbound_group(hex(olm, 'alice_ik'), hex(first, 'olm'))), 'group_key');
    });

    test('reads the message photo record', () => {
        const photos = section(vectors['photos_dm']);
        const record = glue.record_parse(hex(photos, 'record'));
        assert.equal(toHex(record.photo_set()), str(photos, 'photo_set'));
        assert.equal(glue.frank_check(hex(photos, 'fk'), hex(photos, 'record'), hex(photos, 'c_f')), true);
        const opened = glue.plaintext_open(hex(photos, 'plaintext'));
        assert.equal(toHex(opened.record()), str(photos, 'record'));
    });

    test('member and recipient lists over the limit are refused', () => {
        const ascending = (count: number): Uint8Array => {
            const out = new Uint8Array(count * 16);
            for (let index = 0; index < count; index += 1) {
                out[index * 16 + 14] = (index + 1) >> 8;
                out[index * 16 + 15] = (index + 1) & 0xff;
            }
            return out;
        };
        assert.equal(glue.group_members(ascending(100)).length, 2 + 100 * 16);
        assert.equal(code(() => glue.group_members(ascending(101))), 'group_epoch');
        const sender = new glue.GroupSender(group, 1, 1, 1);
        assert.equal(sender.missing(ascending(500)).length, 500 * 16);
        assert.equal(code(() => sender.missing(ascending(501))), 'group_key');
        assert.equal(code(() => sender.held_outside(ascending(501))), 'group_key');
        sender.free();
    });

    test('refuses every negative case with its code', () => {
        const epochs = rows(groupEpochs['epochs']);
        const sessions = rows(section(vectors['megolm'])['sessions']);
        const control = section(vectors['group_control']);
        const shares = rows(control['sender_shares']);
        const cases = rows(vectors['group_negative']);
        assert.ok(cases.length >= 60);
        for (const item of cases) {
            const input = hex(item, 'input');
            let outcome = 'unknown';
            switch (str(item, 'format')) {
                case 'dxgl': {
                    const log = new glue.GroupLog(1, group, group);
                    rows(groupLog['log'])
                        .slice(0, num(item, 'at'))
                        .forEach((entry) => log.push(hex(entry, 'entry'), undefined));
                    outcome = code(() => log.push(input, undefined));
                    break;
                }
                case 'dxcl': {
                    const crew = new glue.CrewLog(group);
                    outcome = code(() => crew.push(input, undefined));
                    break;
                }
                case 'dxge': {
                    const index = num(item, 'epoch_index');
                    const log = logUntil(index, num(epochs[index] ?? {}, 'log_seq') + 1);
                    outcome = code(() => log.push_epoch(input, members(hex(item, 'members'))));
                    break;
                }
                case 'dxgs': {
                    const epoch = num(item, 'epoch');
                    const gsk = hex(epochs[Math.min(epoch, 4) - 1] ?? {}, 'gsk');
                    const log = logUntil(epochs.length, 8);
                    outcome = code(() => log.check_state(glue.group_state_open(gsk, input, group, epoch), num(item, 'highest')));
                    break;
                }
                case 'dxgk':
                    outcome = code(() => glue.dxgk_parse(input));
                    break;
                case 'dxgm':
                    outcome = code(() => glue.dxgm_parse(input));
                    break;
                case 'key_share': {
                    const index = num(item, 'epoch_index');
                    const log = logUntil(index + 1, num(epochs[index] ?? {}, 'log_seq') + 1);
                    outcome = code(() => log.accept_share(glue.group_key_share_open(input, fromHex('22'.repeat(16))), hex(item, 'me'), item['listed'] === true, 0x7fff_ffff));
                    break;
                }
                case 'megolm_open': {
                    const index = num(item, 'session');
                    const session = sessions[index] ?? {};
                    const base = hex(shares[index] ?? {}, 'plaintext');
                    const claimed = new Uint8Array(base);
                    claimed.set(hex(item, 'claim_user'), 4 + 1 + 16 + 1 + 4);
                    const inbound = glue.group_key_share_open(claimed, hex(item, 'claim_device')).inbound();
                    if (num(item, 'advance') > 0) {
                        inbound.advance_to(num(item, 'advance'));
                    }
                    assert.equal(toHex(inbound.session_id()), str(session, 'session_id'));
                    outcome = code(() => inbound.decrypt(input, hex(item, 'c_f')));
                    break;
                }
                default:
                    break;
            }
            assert.equal(outcome, str(item, 'code'), str(item, 'name'));
        }
    });
});
