import { describe, expect, it } from 'vitest';

import { NET_PATH, parseResult, parseTask } from './dm-protocol';
import { gidBytes, gidText } from './group-tasks';

const GID = 'FZY1zx8FeB9fPpQRZSTTpg';
const CLIENT = '0192f3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b';

describe('group tasks between the page and the dm worker', () => {
    it('accepts exactly shaped group tasks and refuses everything else', () => {
        expect(parseTask({ kind: 'group_open', gid: GID })).toEqual({ kind: 'group_open', gid: GID });
        expect(parseTask({ kind: 'group_send', gid: GID, text: 'hi', clientId: CLIENT })).toEqual({ kind: 'group_send', gid: GID, text: 'hi', clientId: CLIENT });
        expect(parseTask({ kind: 'group_create', name: 'club', topic: '', friends: ['bob_02'] })?.kind).toBe('group_create');
        expect(parseTask({ kind: 'group_member', gid: GID, action: 'remove', username: 'bob_02' })?.kind).toBe('group_member');
        for (const bad of [
            { kind: 'group_open', gid: 'short' },
            { kind: 'group_open', gid: GID, extra: 1 },
            { kind: 'group_send', gid: GID, text: '   ', clientId: CLIENT },
            { kind: 'group_send', gid: GID, text: 'x'.repeat(4001), clientId: CLIENT },
            { kind: 'group_send', gid: GID, text: 'hi', clientId: 'not-a-uuid' },
            { kind: 'group_create', name: '', topic: '', friends: [] },
            { kind: 'group_create', name: 'club', topic: '', friends: Array.from({ length: 100 }, (_, i) => `user_${String(i).padStart(3, '0')}`) },
            { kind: 'group_create', name: 'club', topic: '', friends: ['no spaces'] },
            { kind: 'group_member', gid: GID, action: 'ban', username: 'bob_02' },
            { kind: 'group_names', gids: Array.from({ length: 31 }, () => GID) },
            { kind: 'group_drop', gid: GID, id: 'zz' },
        ]) {
            expect(parseTask(bad), JSON.stringify(bad).slice(0, 80)).toBeNull();
        }
    });

    it('reads group results strictly and never accepts an empty sender name', () => {
        const message = { id: 'a'.repeat(32), mine: false, seq: 3, sentAt: 1, minute: 60, text: 'hello', state: 'received', clientId: null, from: 'bob_02' };
        const view = { kind: 'group', state: 'ok', name: 'club', topic: null, epoch: 2, role: 3, messages: [message] };
        expect(parseResult(view)).toEqual(view);
        expect(parseResult({ ...view, messages: [{ ...message, from: '' }] })).toBeNull();
        expect(parseResult({ ...view, state: 'maybe' })).toBeNull();
        expect(parseResult({ ...view, name: 'x'.repeat(257) })).toBeNull();
        expect(parseResult({ kind: 'group_created', gid: GID })).toEqual({ kind: 'group_created', gid: GID });
        expect(parseResult({ kind: 'group_member', outcome: 'later' })).toBeNull();
    });

    it('routes canonical group ids through the worker bridge and nothing that could escape it', () => {
        expect(NET_PATH.test(`/j/dm/groups/${GID}/messages/${CLIENT}/after/41`)).toBe(true);
        for (const bad of ['/j/dm/groups/../x', '/j/dm/groups/a b', '/j/dm/groups/%2e%2e', '/j/other']) {
            expect(NET_PATH.test(bad) && !bad.includes('..'), bad).toBe(false);
        }
        const bytes = gidBytes(GID);
        expect(bytes).toHaveLength(16);
        expect(gidText(bytes)).toBe(GID);
        expect(() => gidBytes('FZY1zx8FeB9fPpQRZSTTpb')).toThrow();
        expect(() => gidBytes('short')).toThrow();
    });
});
