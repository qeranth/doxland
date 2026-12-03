import {
    Akc1View,
    Aki1View,
    CopyView,
    Cpe1Record,
    Cpe1View,
    CrewLog,
    Device,
    DxdmView,
    DxidView,
    EpochView,
    GroupChannel,
    GroupEpochView,
    GroupInbound,
    GroupInboundSession,
    GroupLog,
    GroupSender,
    Identity,
    IdentityDraft,
    Inbound,
    InvitationView,
    KeyShareView,
    MessageHeaderView,
    Opened,
    OpenedGroupView,
    Outgoing,
    PrekeyView,
    RecordView,
    RosterView,
    Session,
    SignedStateView,
    akc1_aad,
    akc1_assemble,
    akc1_info,
    akc1_parse,
    aki1_parse,
    cpe1_aad,
    cpe1_assemble,
    cpe1_info,
    cpe1_open_record,
    cpe1_parse,
    cpe1_record,
    dxdm_build,
    dxdm_parse,
    dxgk_build,
    dxgk_parse,
    dxgm_parse,
    dxid_parse,
    epoch_kid,
    epoch_verify,
    frank,
    frank_check,
    grant_seal,
    group_clean_name,
    group_clean_topic,
    group_invitation_open,
    group_key_share_open,
    group_kid,
    group_members,
    group_members_parse,
    group_new_state_key,
    group_state_key_share,
    group_state_open,
    group_state_seal,
    initSync,
    link_open,
    link_seal,
    outgoing_group_text,
    plaintext_open,
    plaintext_seal,
    prekey_verify,
    record_parse,
    record_photos,
    record_text,
    roster_build,
    roster_verify,
    safety_number,
    store_aad,
    store_info,
} from 'virtual:doxland-messages-glue';

import { parseToWorker, type FromWorker, type NetMethod } from '../lib/dm-protocol';
import { indexedRecords } from '../lib/dm-store';
import { DmFailure, runDmTask, type DmGlue, type NetReply } from '../lib/dm-tasks';
import { currentSession, indexedStore } from '../lib/keyring-store';
import { loadPinnedWasm } from '../lib/wasm-loader';

const glue: DmGlue = {
    initSync,
    store_info,
    store_aad,
    IdentityDraft,
    Aki1View,
    DxidView,
    Identity,
    RosterView,
    Device,
    PrekeyView,
    Session,
    Inbound,
    DxdmView,
    Opened,
    RecordView,
    CrewLog,
    EpochView,
    Akc1View,
    Cpe1View,
    Cpe1Record,
    aki1_parse,
    dxid_parse,
    roster_build,
    roster_verify,
    prekey_verify,
    dxdm_build,
    dxdm_parse,
    record_text,
    record_photos,
    plaintext_seal,
    plaintext_open,
    record_parse,
    frank,
    frank_check,
    safety_number,
    epoch_verify,
    link_open,
    link_seal,
    epoch_kid,
    grant_seal,
    akc1_info,
    akc1_aad,
    akc1_parse,
    akc1_assemble,
    cpe1_info,
    cpe1_aad,
    cpe1_record,
    cpe1_parse,
    cpe1_open_record,
    cpe1_assemble,
    GroupEpochView,
    GroupLog,
    SignedStateView,
    GroupChannel,
    GroupInbound,
    CopyView,
    KeyShareView,
    InvitationView,
    GroupSender,
    GroupInboundSession,
    OpenedGroupView,
    MessageHeaderView,
    Outgoing,
    group_kid,
    group_new_state_key,
    group_members,
    group_members_parse,
    group_clean_name,
    group_clean_topic,
    group_state_seal,
    group_state_open,
    dxgk_build,
    dxgk_parse,
    dxgm_parse,
    group_state_key_share,
    group_key_share_open,
    group_invitation_open,
    outgoing_group_text,
};
const NET_TIMEOUT_MS = 60_000;
let started = false;
let nextNet = 1;
const waiting = new Map<number, (reply: NetReply) => void>();

function send(message: FromWorker): void {
    postMessage(message);
}

function net(method: NetMethod, path: string, body?: unknown): Promise<NetReply> {
    const id = nextNet;
    nextNet += 1;
    return new Promise<NetReply>((resolve) => {
        const timer = setTimeout(() => {
            waiting.delete(id);
            resolve({ status: 0, body: null });
        }, NET_TIMEOUT_MS);
        waiting.set(id, (reply) => {
            clearTimeout(timer);
            resolve(reply);
        });
        send({ type: 'net', id, method, path, body: body ?? null });
    });
}

function random(length: number): Uint8Array<ArrayBuffer> {
    return crypto.getRandomValues(new Uint8Array(length));
}

async function lock<T>(name: string, run: () => Promise<T>): Promise<T> {
    const locks = typeof navigator === 'object' ? navigator.locks : undefined;
    if (locks === undefined || typeof locks.request !== 'function') {
        throw new DmFailure('unsupported');
    }
    return locks.request(name, { mode: 'exclusive' }, run);
}

addEventListener('message', (event: MessageEvent<unknown>) => {
    const message = parseToWorker(event.data);
    if (message?.type === 'net_reply') {
        const resolve = waiting.get(message.id);
        waiting.delete(message.id);
        resolve?.({ status: message.status, body: message.body });
        return;
    }
    if (message === null || started) {
        send({ type: 'failed', code: 'unsupported' });
        return;
    }
    started = true;
    const subtle = globalThis.isSecureContext && typeof crypto.subtle === 'object' ? crypto.subtle : null;
    if (subtle === null || typeof indexedDB !== 'object') {
        send({ type: 'failed', code: 'unsupported' });
        return;
    }
    loadPinnedWasm(__DOXLAND_WASM__, location.origin)
        .then((bytes) => {
            try {
                glue.initSync({ module: bytes });
            } catch {
                throw new DmFailure('unsupported');
            }
            return runDmTask(
                {
                    glue,
                    subtle,
                    random,
                    net,
                    backend: indexedRecords(indexedDB),
                    vaultKey: (vault) => currentSession(indexedStore(indexedDB), vault.marker, vault.user, vault.now),
                    lock,
                    now: () => Date.now(),
                },
                message.vault,
                message.task,
                message.me,
            );
        })
        .then(
            (result) => {
                send({ type: 'result', result });
            },
            (error: unknown) => {
                send({ type: 'failed', code: error instanceof DmFailure ? error.code : 'failed' });
            },
        );
});
