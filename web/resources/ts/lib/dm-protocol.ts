export const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
export const USERNAME = /^[A-Za-z0-9_]{3,24}$/;
export const NET_PATH = /^\/j\/dm\/[A-Za-z0-9/_-]{1,200}$/;
export const GROUP_ID = /^[A-Za-z0-9_-]{21}[AQgw]$/;
export const MAX_GROUP_NAME = 64;
export const MAX_GROUP_TOPIC = 300;
export const MAX_GROUP_FRIENDS = 99;
export const MAX_TEXT_CHARS = 4000;
export const MAX_NET_BODY = 327_680;
export const MAX_REPLY_BYTES = 2_097_152;
export const MAX_HISTORY = 500;
export const MAX_REPORT_ITEMS = 10;
export const MAX_PHOTO_SET = 8192;
export const NET_METHODS = ['GET', 'POST', 'PUT', 'DELETE'] as const;

export type NetMethod = (typeof NET_METHODS)[number];

export interface DmVault {
    readonly user: string;
    readonly marker: string;
    readonly now: number;
}

export type DmTask =
    | { readonly kind: 'setup' }
    | { readonly kind: 'keep' }
    | { readonly kind: 'defer'; readonly to: string; readonly peer: string; readonly text: string; readonly clientId: string; readonly limit: number }
    | { readonly kind: 'drop'; readonly peer: string; readonly id: string }
    | { readonly kind: 'receive' }
    | { readonly kind: 'send'; readonly to: string; readonly text: string; readonly photoSet: Uint8Array<ArrayBuffer> | null; readonly photos: readonly unknown[]; readonly clientId: string }
    | { readonly kind: 'resend'; readonly to: string; readonly clientId: string }
    | { readonly kind: 'history'; readonly peer: string; readonly with: string }
    | { readonly kind: 'previews'; readonly peers: readonly string[] }
    | { readonly kind: 'safety'; readonly with: string }
    | { readonly kind: 'verify'; readonly with: string }
    | { readonly kind: 'confirm'; readonly with: string }
    | { readonly kind: 'report'; readonly peer: string; readonly ids: readonly string[] }
    | { readonly kind: 'forget' }
    | { readonly kind: 'reset' }
    | { readonly kind: 'crew_sync'; readonly tag: string; readonly crew: string; readonly rotationDue: boolean }
    | { readonly kind: 'crew_titles'; readonly tag: string; readonly crew: string; readonly items: readonly CrewItem[] }
    | { readonly kind: 'crew_open'; readonly tag: string; readonly crew: string; readonly item: CrewItem }
    | { readonly kind: 'crew_entry'; readonly tag: string; readonly crew: string; readonly root: string; readonly key: string; readonly revision: number; readonly titleRecord: string }
    | { readonly kind: 'crew_add'; readonly tag: string; readonly crew: string; readonly subject: string }
    | { readonly kind: 'group_create'; readonly name: string; readonly topic: string; readonly friends: readonly string[] }
    | { readonly kind: 'group_open'; readonly gid: string }
    | { readonly kind: 'group_send'; readonly gid: string; readonly text: string; readonly clientId: string }
    | { readonly kind: 'group_drop'; readonly gid: string; readonly id: string }
    | { readonly kind: 'group_member'; readonly gid: string; readonly action: GroupMemberAction; readonly username: string }
    | { readonly kind: 'group_edit'; readonly gid: string; readonly name: string; readonly topic: string }
    | { readonly kind: 'group_join'; readonly gid: string }
    | { readonly kind: 'group_names'; readonly gids: readonly string[] }
    | { readonly kind: 'group_report'; readonly gid: string; readonly ids: readonly string[]; readonly state: boolean };

export type GroupMemberAction = 'add' | 'remove' | 'admin' | 'member' | 'transfer' | 'reaffirm' | 'leave' | 'delete';

export interface GroupMessage {
    readonly id: string;
    readonly mine: boolean;
    readonly seq: number | null;
    readonly sentAt: number;
    readonly minute: number | null;
    readonly text: string | null;
    readonly state: 'sending' | 'sent' | 'failed' | 'received' | 'unreadable';
    readonly clientId: string | null;
    readonly from: string | null;
}

export type GroupState = 'ok' | 'waiting_key' | 'failed' | 'no_device';

export interface CrewItem {
    readonly root: string;
    readonly entry: string;
    readonly epoch: number;
}

export interface DmMessage {
    readonly id: string;
    readonly mine: boolean;
    readonly seq: number | null;
    readonly sentAt: number;
    readonly minute: number | null;
    readonly text: string | null;
    readonly photoSet: Uint8Array<ArrayBuffer> | null;
    readonly state: 'sending' | 'sent' | 'failed' | 'received' | 'unreadable' | 'waiting';
    readonly clientId: string | null;
}

export type DmResult =
    | { readonly kind: 'ready'; readonly device: string | null; readonly notice: 'none' | 'removed' | 'full' | 'device_added' }
    | { readonly kind: 'received'; readonly peers: readonly string[]; readonly count: number }
    | { readonly kind: 'sent'; readonly id: string; readonly state: 'sent' | 'failed' | 'waiting'; readonly code: string | null }
    | { readonly kind: 'history'; readonly messages: readonly DmMessage[]; readonly changed: boolean; readonly paused: boolean }
    | { readonly kind: 'previews'; readonly texts: readonly (string | null)[] }
    | { readonly kind: 'safety'; readonly number: string; readonly verified: boolean; readonly changed: boolean }
    | { readonly kind: 'report'; readonly items: readonly ReportItem[] }
    | { readonly kind: 'done' }
    | { readonly kind: 'crew'; readonly state: CrewState; readonly epoch: number }
    | { readonly kind: 'crew_titles'; readonly titles: readonly (string | null)[] }
    | { readonly kind: 'crew_key'; readonly fragment: string }
    | { readonly kind: 'crew_entry'; readonly entry: string }
    | { readonly kind: 'crew_add'; readonly entry: string | null; readonly grant: string | null }
    | { readonly kind: 'group'; readonly state: GroupState; readonly name: string | null; readonly topic: string | null; readonly epoch: number; readonly role: number; readonly messages: readonly GroupMessage[] }
    | { readonly kind: 'group_created'; readonly gid: string }
    | { readonly kind: 'group_member'; readonly outcome: 'added' | 'invited' | 'done' }
    | { readonly kind: 'group_names'; readonly names: readonly (string | null)[] }
    | { readonly kind: 'group_report'; readonly report: 'messages' | 'state'; readonly items: readonly GroupReportItem[] };

export type GroupReportItem = Readonly<Record<string, string | number>>;

export type CrewState = 'ok' | 'waiting_key' | 'waiting_admin' | 'failed';
export const CREW_TAG = /^[a-z][a-z0-9]{1,4}$/;
const B64_ROOT = /^[A-Za-z0-9_-]{43}$/;
const B64_CPE1 = /^[A-Za-z0-9_-]{782}$/;
const B64_TITLE = /^[A-Za-z0-9_-]{683}$/;

export interface ReportItem {
    readonly seq: number;
    readonly record: string;
    readonly fk: string;
    readonly c_f: string;
    readonly rt: string;
    readonly from_device: string;
    readonly to_device: string;
    readonly minute: number;
}

export type ToWorker =
    | { readonly type: 'task'; readonly vault: DmVault; readonly me: string; readonly task: DmTask }
    | { readonly type: 'net_reply'; readonly id: number; readonly status: number; readonly body: unknown };

export type FromWorker =
    | { readonly type: 'net'; readonly id: number; readonly method: NetMethod; readonly path: string; readonly body: unknown }
    | { readonly type: 'result'; readonly result: DmResult }
    | { readonly type: 'failed'; readonly code: string };

type Fields = Readonly<Record<string, unknown>>;

function record(value: unknown, keys: readonly string[]): Fields | null {
    if (typeof value !== 'object' || value === null || Array.isArray(value)) {
        return null;
    }
    const own = Object.keys(value);
    return own.length === keys.length && keys.every((key) => Object.hasOwn(value, key)) ? (value as Fields) : null;
}

function uuid(value: unknown): value is string {
    return typeof value === 'string' && UUID.test(value);
}

function username(value: unknown): value is string {
    return typeof value === 'string' && USERNAME.test(value);
}

function groupId(value: unknown): value is string {
    return typeof value === 'string' && GROUP_ID.test(value);
}

function text(value: unknown, max: number): value is string {
    return typeof value === 'string' && value.length <= max;
}

function setBytes(value: unknown): value is Uint8Array<ArrayBuffer> | null {
    return value === null || (value instanceof Uint8Array && value.buffer instanceof ArrayBuffer && value.length > 0 && value.length <= MAX_PHOTO_SET);
}

function isCrewItem(value: unknown): value is CrewItem {
    const data = record(value, ['root', 'entry', 'epoch']);
    return data !== null && typeof data['root'] === 'string' && B64_ROOT.test(data['root']) && typeof data['entry'] === 'string' && B64_CPE1.test(data['entry']) && typeof data['epoch'] === 'number' && Number.isSafeInteger(data['epoch']) && data['epoch'] >= 1;
}

function vault(value: unknown): value is DmVault {
    const data = record(value, ['user', 'marker', 'now']);
    return data !== null && uuid(data['user']) && typeof data['marker'] === 'string' && /^[A-Za-z0-9_-]{43}$/.test(data['marker']) && typeof data['now'] === 'number' && Number.isSafeInteger(data['now']) && data['now'] > 0;
}

export function parseTask(value: unknown): DmTask | null {
    if (typeof value !== 'object' || value === null) {
        return null;
    }
    const kind: unknown = Reflect.get(value, 'kind');
    switch (kind) {
        case 'setup':
        case 'keep':
        case 'receive':
        case 'forget':
        case 'reset':
            return record(value, ['kind']) === null ? null : { kind };
        case 'defer': {
            const data = record(value, ['kind', 'to', 'peer', 'text', 'clientId', 'limit']);
            const limit = data?.['limit'];
            if (data === null || !username(data['to']) || !uuid(data['peer']) || typeof data['text'] !== 'string' || data['text'].trim() === '' || [...data['text']].length > MAX_TEXT_CHARS || !uuid(data['clientId']) || (limit !== 1 && limit !== 20)) {
                return null;
            }
            return { kind, to: data['to'], peer: data['peer'], text: data['text'], clientId: data['clientId'], limit };
        }
        case 'drop': {
            const data = record(value, ['kind', 'peer', 'id']);
            return data !== null && uuid(data['peer']) && typeof data['id'] === 'string' && /^[0-9a-f]{32}$/.test(data['id']) ? { kind, peer: data['peer'], id: data['id'] } : null;
        }
        case 'send': {
            const data = record(value, ['kind', 'to', 'text', 'photoSet', 'photos', 'clientId']);
            const photos = data?.['photos'];
            if (data === null || !username(data['to']) || !text(data['text'], MAX_TEXT_CHARS * 2) || !setBytes(data['photoSet']) || !Array.isArray(photos) || photos.length > 4 || !uuid(data['clientId'])) {
                return null;
            }
            return { kind, to: data['to'], text: data['text'], photoSet: data['photoSet'], photos, clientId: data['clientId'] };
        }
        case 'resend': {
            const data = record(value, ['kind', 'to', 'clientId']);
            return data !== null && username(data['to']) && uuid(data['clientId']) ? { kind, to: data['to'], clientId: data['clientId'] } : null;
        }
        case 'history': {
            const data = record(value, ['kind', 'peer', 'with']);
            return data !== null && uuid(data['peer']) && username(data['with']) ? { kind, peer: data['peer'], with: data['with'] } : null;
        }
        case 'previews': {
            const data = record(value, ['kind', 'peers']);
            const peers = data?.['peers'];
            return data !== null && Array.isArray(peers) && peers.length <= 30 && peers.every(uuid) ? { kind, peers } : null;
        }
        case 'safety':
        case 'verify':
        case 'confirm': {
            const data = record(value, ['kind', 'with']);
            return data !== null && username(data['with']) ? { kind, with: data['with'] } : null;
        }
        case 'crew_sync': {
            const data = record(value, ['kind', 'tag', 'crew', 'rotationDue']);
            return data !== null && typeof data['tag'] === 'string' && CREW_TAG.test(data['tag']) && uuid(data['crew']) && typeof data['rotationDue'] === 'boolean' ? { kind, tag: data['tag'], crew: data['crew'], rotationDue: data['rotationDue'] } : null;
        }
        case 'crew_titles': {
            const data = record(value, ['kind', 'tag', 'crew', 'items']);
            const items = data?.['items'];
            return data !== null && typeof data['tag'] === 'string' && CREW_TAG.test(data['tag']) && uuid(data['crew']) && Array.isArray(items) && items.length <= 100 && items.every(isCrewItem) ? { kind, tag: data['tag'], crew: data['crew'], items } : null;
        }
        case 'crew_open': {
            const data = record(value, ['kind', 'tag', 'crew', 'item']);
            return data !== null && typeof data['tag'] === 'string' && CREW_TAG.test(data['tag']) && uuid(data['crew']) && isCrewItem(data['item']) ? { kind, tag: data['tag'], crew: data['crew'], item: data['item'] } : null;
        }
        case 'crew_entry': {
            const data = record(value, ['kind', 'tag', 'crew', 'root', 'key', 'revision', 'titleRecord']);
            if (data === null || typeof data['tag'] !== 'string' || !CREW_TAG.test(data['tag']) || !uuid(data['crew']) || typeof data['root'] !== 'string' || !B64_ROOT.test(data['root']) || typeof data['key'] !== 'string' || !B64_ROOT.test(data['key']) || typeof data['revision'] !== 'number' || !Number.isSafeInteger(data['revision']) || data['revision'] < 0 || data['revision'] > 99 || typeof data['titleRecord'] !== 'string' || !B64_TITLE.test(data['titleRecord'])) {
                return null;
            }
            return { kind, tag: data['tag'], crew: data['crew'], root: data['root'], key: data['key'], revision: data['revision'], titleRecord: data['titleRecord'] };
        }
        case 'crew_add': {
            const data = record(value, ['kind', 'tag', 'crew', 'subject']);
            return data !== null && typeof data['tag'] === 'string' && CREW_TAG.test(data['tag']) && uuid(data['crew']) && uuid(data['subject']) ? { kind, tag: data['tag'], crew: data['crew'], subject: data['subject'] } : null;
        }
        case 'group_create': {
            const data = record(value, ['kind', 'name', 'topic', 'friends']);
            const friends = data?.['friends'];
            if (data === null || !text(data['name'], MAX_GROUP_NAME * 4) || data['name'].trim() === '' || !text(data['topic'], MAX_GROUP_TOPIC * 4) || !Array.isArray(friends) || friends.length > MAX_GROUP_FRIENDS || !friends.every(username)) {
                return null;
            }
            return { kind, name: data['name'], topic: data['topic'], friends };
        }
        case 'group_open':
        case 'group_join': {
            const data = record(value, ['kind', 'gid']);
            return data !== null && groupId(data['gid']) ? { kind, gid: data['gid'] } : null;
        }
        case 'group_send': {
            const data = record(value, ['kind', 'gid', 'text', 'clientId']);
            if (data === null || !groupId(data['gid']) || typeof data['text'] !== 'string' || data['text'].trim() === '' || [...data['text']].length > MAX_TEXT_CHARS || !uuid(data['clientId'])) {
                return null;
            }
            return { kind, gid: data['gid'], text: data['text'], clientId: data['clientId'] };
        }
        case 'group_drop': {
            const data = record(value, ['kind', 'gid', 'id']);
            return data !== null && groupId(data['gid']) && typeof data['id'] === 'string' && /^[0-9a-f]{32}$/.test(data['id']) ? { kind, gid: data['gid'], id: data['id'] } : null;
        }
        case 'group_member': {
            const data = record(value, ['kind', 'gid', 'action', 'username']);
            const action = data?.['action'];
            const actions: readonly unknown[] = ['add', 'remove', 'admin', 'member', 'transfer', 'reaffirm', 'leave', 'delete'];
            if (data === null || !groupId(data['gid']) || !actions.includes(action) || !username(data['username'])) {
                return null;
            }
            return { kind, gid: data['gid'], action: action as GroupMemberAction, username: data['username'] };
        }
        case 'group_edit': {
            const data = record(value, ['kind', 'gid', 'name', 'topic']);
            if (data === null || !groupId(data['gid']) || !text(data['name'], MAX_GROUP_NAME * 4) || data['name'].trim() === '' || !text(data['topic'], MAX_GROUP_TOPIC * 4)) {
                return null;
            }
            return { kind, gid: data['gid'], name: data['name'], topic: data['topic'] };
        }
        case 'group_names': {
            const data = record(value, ['kind', 'gids']);
            const gids = data?.['gids'];
            return data !== null && Array.isArray(gids) && gids.length <= 30 && gids.every(groupId) ? { kind, gids } : null;
        }
        case 'group_report': {
            const data = record(value, ['kind', 'gid', 'ids', 'state']);
            const ids = data?.['ids'];
            if (data === null || !groupId(data['gid']) || typeof data['state'] !== 'boolean' || !Array.isArray(ids) || ids.length > MAX_REPORT_ITEMS || !ids.every((id) => typeof id === 'string' && /^[0-9a-f]{32}$/.test(id)) || (ids.length === 0) !== data['state']) {
                return null;
            }
            return { kind, gid: data['gid'], ids, state: data['state'] };
        }
        case 'report': {
            const data = record(value, ['kind', 'peer', 'ids']);
            const ids = data?.['ids'];
            return data !== null && uuid(data['peer']) && Array.isArray(ids) && ids.length >= 1 && ids.length <= MAX_REPORT_ITEMS && ids.every((id) => typeof id === 'string' && /^[0-9a-f]{32}$/.test(id)) ? { kind, peer: data['peer'], ids } : null;
        }
        default:
            return null;
    }
}

export function parseToWorker(value: unknown): ToWorker | null {
    if (typeof value !== 'object' || value === null) {
        return null;
    }
    if (Reflect.get(value, 'type') === 'task') {
        const data = record(value, ['type', 'vault', 'me', 'task']);
        const task = data === null ? null : parseTask(data['task']);
        return data !== null && vault(data['vault']) && username(data['me']) && task !== null ? { type: 'task', vault: data['vault'], me: data['me'], task } : null;
    }
    const reply = record(value, ['type', 'id', 'status', 'body']);
    if (reply !== null && reply['type'] === 'net_reply' && typeof reply['id'] === 'number' && Number.isSafeInteger(reply['id']) && typeof reply['status'] === 'number' && Number.isInteger(reply['status']) && reply['status'] >= 0 && reply['status'] <= 599) {
        return { type: 'net_reply', id: reply['id'], status: reply['status'], body: reply['body'] };
    }
    return null;
}

function isMessage(value: unknown): value is DmMessage {
    const data = record(value, ['id', 'mine', 'seq', 'sentAt', 'minute', 'text', 'photoSet', 'state', 'clientId']);
    if (data === null) {
        return false;
    }
    const state = data['state'];
    return (
        typeof data['id'] === 'string' &&
        /^[0-9a-f]{32}$/.test(data['id']) &&
        typeof data['mine'] === 'boolean' &&
        (data['seq'] === null || (typeof data['seq'] === 'number' && Number.isSafeInteger(data['seq']) && data['seq'] >= 0)) &&
        typeof data['sentAt'] === 'number' &&
        Number.isFinite(data['sentAt']) &&
        (data['minute'] === null || (typeof data['minute'] === 'number' && Number.isSafeInteger(data['minute']))) &&
        (data['text'] === null || text(data['text'], 16_000)) &&
        setBytes(data['photoSet']) &&
        (state === 'sending' || state === 'sent' || state === 'failed' || state === 'received' || state === 'unreadable' || state === 'waiting') &&
        (data['clientId'] === null || uuid(data['clientId']))
    );
}

function isGroupMessage(value: unknown): value is GroupMessage {
    const data = record(value, ['id', 'mine', 'seq', 'sentAt', 'minute', 'text', 'state', 'clientId', 'from']);
    if (data === null) {
        return false;
    }
    const state = data['state'];
    return (
        typeof data['id'] === 'string' &&
        /^[0-9a-f]{32}$/.test(data['id']) &&
        typeof data['mine'] === 'boolean' &&
        (data['seq'] === null || (typeof data['seq'] === 'number' && Number.isSafeInteger(data['seq']) && data['seq'] >= 0)) &&
        typeof data['sentAt'] === 'number' &&
        Number.isFinite(data['sentAt']) &&
        (data['minute'] === null || (typeof data['minute'] === 'number' && Number.isSafeInteger(data['minute']))) &&
        (data['text'] === null || text(data['text'], 16_000)) &&
        (state === 'sending' || state === 'sent' || state === 'failed' || state === 'received' || state === 'unreadable') &&
        (data['clientId'] === null || uuid(data['clientId'])) &&
        (data['from'] === null || username(data['from']))
    );
}

function isGroupReportItem(value: unknown): value is GroupReportItem {
    if (typeof value !== 'object' || value === null || Array.isArray(value)) {
        return false;
    }
    const entries = Object.entries(value);
    return entries.length >= 3 && entries.length <= 12 && entries.every(([key, item]) => /^[a-z][a-z_]{0,23}$/.test(key) && ((typeof item === 'number' && Number.isSafeInteger(item) && item >= 0) || (typeof item === 'string' && /^[A-Za-z0-9_-]{1,30000}$/.test(item))));
}

function isReportItem(value: unknown): value is ReportItem {
    const data = record(value, ['seq', 'record', 'fk', 'c_f', 'rt', 'from_device', 'to_device', 'minute']);
    const b64 = (item: unknown, max: number): boolean => typeof item === 'string' && item.length <= max && /^[A-Za-z0-9_-]+$/.test(item);
    return data !== null && typeof data['seq'] === 'number' && Number.isSafeInteger(data['seq']) && b64(data['record'], 30_000) && b64(data['fk'], 43) && b64(data['c_f'], 43) && b64(data['rt'], 43) && uuid(data['from_device']) && uuid(data['to_device']) && typeof data['minute'] === 'number' && Number.isSafeInteger(data['minute']);
}

export function parseResult(value: unknown): DmResult | null {
    if (typeof value !== 'object' || value === null) {
        return null;
    }
    const kind: unknown = Reflect.get(value, 'kind');
    switch (kind) {
        case 'ready': {
            const data = record(value, ['kind', 'device', 'notice']);
            const notice = data?.['notice'];
            return data !== null && (data['device'] === null || uuid(data['device'])) && (notice === 'none' || notice === 'removed' || notice === 'full' || notice === 'device_added') ? { kind, device: data['device'], notice } : null;
        }
        case 'received': {
            const data = record(value, ['kind', 'peers', 'count']);
            const peers = data?.['peers'];
            return data !== null && Array.isArray(peers) && peers.length <= 100 && peers.every(uuid) && typeof data['count'] === 'number' && Number.isSafeInteger(data['count']) ? { kind, peers, count: data['count'] } : null;
        }
        case 'sent': {
            const data = record(value, ['kind', 'id', 'state', 'code']);
            const state = data?.['state'];
            return data !== null && typeof data['id'] === 'string' && /^[0-9a-f]{32}$/.test(data['id']) && (state === 'sent' || state === 'failed' || state === 'waiting') && (data['code'] === null || text(data['code'], 64)) ? { kind, id: data['id'], state, code: data['code'] } : null;
        }
        case 'history': {
            const data = record(value, ['kind', 'messages', 'changed', 'paused']);
            const messages = data?.['messages'];
            return data !== null && Array.isArray(messages) && messages.length <= MAX_HISTORY && messages.every(isMessage) && typeof data['changed'] === 'boolean' && typeof data['paused'] === 'boolean' ? { kind, messages, changed: data['changed'], paused: data['paused'] } : null;
        }
        case 'previews': {
            const data = record(value, ['kind', 'texts']);
            const texts = data?.['texts'];
            return data !== null && Array.isArray(texts) && texts.length <= 30 && texts.every((item) => item === null || text(item, 16_000)) ? { kind, texts } : null;
        }
        case 'safety': {
            const data = record(value, ['kind', 'number', 'verified', 'changed']);
            return data !== null && typeof data['number'] === 'string' && /^[0-9]{60}$/.test(data['number']) && typeof data['verified'] === 'boolean' && typeof data['changed'] === 'boolean' ? { kind, number: data['number'], verified: data['verified'], changed: data['changed'] } : null;
        }
        case 'report': {
            const data = record(value, ['kind', 'items']);
            const items = data?.['items'];
            return data !== null && Array.isArray(items) && items.length >= 1 && items.length <= MAX_REPORT_ITEMS && items.every(isReportItem) ? { kind, items } : null;
        }
        case 'done':
            return record(value, ['kind']) === null ? null : { kind };
        case 'crew': {
            const data = record(value, ['kind', 'state', 'epoch']);
            const state = data?.['state'];
            return data !== null && (state === 'ok' || state === 'waiting_key' || state === 'waiting_admin' || state === 'failed') && typeof data['epoch'] === 'number' && Number.isSafeInteger(data['epoch']) ? { kind, state, epoch: data['epoch'] } : null;
        }
        case 'crew_titles': {
            const data = record(value, ['kind', 'titles']);
            const titles = data?.['titles'];
            return data !== null && Array.isArray(titles) && titles.length <= 100 && titles.every((item) => item === null || text(item, 480)) ? { kind, titles } : null;
        }
        case 'crew_key': {
            const data = record(value, ['kind', 'fragment']);
            return data !== null && typeof data['fragment'] === 'string' && /^k2=[A-Za-z0-9_-]{43}$/.test(data['fragment']) ? { kind, fragment: data['fragment'] } : null;
        }
        case 'crew_entry': {
            const data = record(value, ['kind', 'entry']);
            return data !== null && typeof data['entry'] === 'string' && B64_CPE1.test(data['entry']) ? { kind, entry: data['entry'] } : null;
        }
        case 'group': {
            const data = record(value, ['kind', 'state', 'name', 'topic', 'epoch', 'role', 'messages']);
            const state = data?.['state'];
            const messages = data?.['messages'];
            if (
                data === null ||
                (state !== 'ok' && state !== 'waiting_key' && state !== 'failed' && state !== 'no_device') ||
                (data['name'] !== null && !text(data['name'], 256)) ||
                (data['topic'] !== null && !text(data['topic'], 1200)) ||
                typeof data['epoch'] !== 'number' ||
                !Number.isSafeInteger(data['epoch']) ||
                typeof data['role'] !== 'number' ||
                !Number.isSafeInteger(data['role']) ||
                !Array.isArray(messages) ||
                messages.length > MAX_HISTORY ||
                !messages.every(isGroupMessage)
            ) {
                return null;
            }
            return { kind, state, name: data['name'], topic: data['topic'], epoch: data['epoch'], role: data['role'], messages };
        }
        case 'group_created': {
            const data = record(value, ['kind', 'gid']);
            return data !== null && groupId(data['gid']) ? { kind, gid: data['gid'] } : null;
        }
        case 'group_member': {
            const data = record(value, ['kind', 'outcome']);
            const outcome = data?.['outcome'];
            return data !== null && (outcome === 'added' || outcome === 'invited' || outcome === 'done') ? { kind, outcome } : null;
        }
        case 'group_report': {
            const data = record(value, ['kind', 'report', 'items']);
            const items = data?.['items'];
            const report = data?.['report'];
            return data !== null && (report === 'messages' || report === 'state') && Array.isArray(items) && items.length >= 1 && items.length <= MAX_REPORT_ITEMS && items.every(isGroupReportItem) ? { kind, report, items } : null;
        }
        case 'group_names': {
            const data = record(value, ['kind', 'names']);
            const names = data?.['names'];
            return data !== null && Array.isArray(names) && names.length <= 30 && names.every((item) => item === null || text(item, 256)) ? { kind, names } : null;
        }
        case 'crew_add': {
            const data = record(value, ['kind', 'entry', 'grant']);
            const entry = data?.['entry'];
            return data !== null && (entry === null || (typeof entry === 'string' && /^[A-Za-z0-9_-]{308}$/.test(entry))) && (data['grant'] === null || (typeof data['grant'] === 'string' && /^[A-Za-z0-9_-]{119}$/.test(data['grant']))) ? { kind, entry: entry as string | null, grant: data['grant'] } : null;
        }
        default:
            return null;
    }
}

export function parseFromWorker(value: unknown): FromWorker | null {
    if (typeof value !== 'object' || value === null) {
        return null;
    }
    switch (Reflect.get(value, 'type')) {
        case 'net': {
            const data = record(value, ['type', 'id', 'method', 'path', 'body']);
            const method = data?.['method'];
            if (data === null || typeof data['id'] !== 'number' || !Number.isSafeInteger(data['id']) || typeof method !== 'string' || !(NET_METHODS as readonly string[]).includes(method) || typeof data['path'] !== 'string' || !NET_PATH.test(data['path']) || data['path'].includes('//')) {
                return null;
            }
            return { type: 'net', id: data['id'], method: method as NetMethod, path: data['path'], body: data['body'] };
        }
        case 'result': {
            const data = record(value, ['type', 'result']);
            const result = data === null ? null : parseResult(data['result']);
            return result === null ? null : { type: 'result', result };
        }
        case 'failed': {
            const data = record(value, ['type', 'code']);
            return data !== null && typeof data['code'] === 'string' && /^[a-z_]{1,40}$/.test(data['code']) ? { type: 'failed', code: data['code'] } : null;
        }
        default:
            return null;
    }
}
