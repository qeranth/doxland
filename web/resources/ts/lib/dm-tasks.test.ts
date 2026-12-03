import { describe, expect, it } from 'vitest';

import { memoryRecords } from '../test/dm-records';
import { fakeDmServer, fakeGlue, type FakeAccount, type FakeDmServer } from '../test/dm-fake';
import { encodeBase64Url } from './base64url';
import type { DmResult, DmTask, DmVault } from './dm-protocol';
import { runDmTask, type DmContext } from './dm-tasks';

const ALICE = 'aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa';
const BOB = 'bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb';

interface Person {
    readonly user: string;
    readonly username: string;
    readonly vault: DmVault;
    readonly context: DmContext;
    readonly backend: ReturnType<typeof memoryRecords>;
}

function serial(): <T>(name: string, run: () => Promise<T>) => Promise<T> {
    const tails = new Map<string, Promise<unknown>>();
    return <T>(name: string, run: () => Promise<T>): Promise<T> => {
        const previous = tails.get(name) ?? Promise.resolve();
        const next = previous.then(run, run);
        tails.set(
            name,
            next.catch(() => undefined),
        );
        return next;
    };
}

async function person(server: FakeDmServer, user: string, username: string): Promise<Person> {
    const account: FakeAccount = { user, username, identity: null, devices: new Map(), pending: new Map() };
    server.accounts.set(user, account);
    const vk = await crypto.subtle.importKey('raw', crypto.getRandomValues(new Uint8Array(32)), 'HKDF', false, ['deriveKey']);
    const backend = memoryRecords();
    const lock = serial();
    return {
        user,
        username,
        backend,
        vault: { user, marker: 'M'.repeat(43), now: 1 },
        context: {
            glue: fakeGlue(),
            subtle: crypto.subtle,
            random: (length) => crypto.getRandomValues(new Uint8Array(length)),
            net: (method, path, body) => Promise.resolve(server.handle(user, method, path, body === undefined ? null : JSON.parse(JSON.stringify(body)))),
            backend,
            vaultKey: () => Promise.resolve(vk),
            lock,
            now: () => Date.UTC(2026, 10, 8, 12, 0),
        },
    };
}

function run(who: Person, task: DmTask): Promise<DmResult> {
    return runDmTask(who.context, who.vault, task, who.username);
}

async function history(who: Person, peer: Person): Promise<readonly { readonly text: string | null; readonly mine: boolean; readonly state: string }[]> {
    const result = await run(who, { kind: 'history', peer: peer.user, with: peer.username });
    return result.kind === 'history' ? result.messages.map((message) => ({ text: message.text, mine: message.mine, state: message.state })) : [];
}

async function pair(): Promise<{ readonly server: FakeDmServer; readonly alice: Person; readonly bob: Person }> {
    const server = fakeDmServer();
    const alice = await person(server, ALICE, 'alice_dm');
    const bob = await person(server, BOB, 'bob_dm');
    expect(await run(alice, { kind: 'setup' })).toMatchObject({ kind: 'ready', notice: 'none' });
    expect(await run(bob, { kind: 'setup' })).toMatchObject({ kind: 'ready', notice: 'none' });
    return { server, alice, bob };
}

describe('message tasks against a fake protocol module and server', () => {
    it('creates an identity and a device once, and keeps the device on the next setup', async () => {
        const { server, alice } = await pair();
        const account = server.accounts.get(ALICE);
        expect(account?.identity?.rosterVersion).toBe(1);
        expect(account?.devices.size).toBe(1);
        const again = await run(alice, { kind: 'setup' });
        expect(again).toMatchObject({ kind: 'ready', notice: 'none' });
        expect(account?.devices.size).toBe(1);
        expect(server.log.filter((line) => line.startsWith(ALICE) && line.endsWith('POST /j/dm/devices'))).toHaveLength(1);
    });

    it('delivers a message end to end, files it on both sides and acknowledges every copy', async () => {
        const { server, alice, bob } = await pair();
        const sent = await run(alice, { kind: 'send', to: 'bob_dm', text: 'hello bob', photoSet: null, photos: [], clientId: crypto.randomUUID() });
        expect(sent).toMatchObject({ kind: 'sent', state: 'sent' });
        expect(await history(alice, bob)).toEqual([{ text: 'hello bob', mine: true, state: 'sent' }]);
        const received = await run(bob, { kind: 'receive' });
        expect(received).toMatchObject({ kind: 'received', count: 1, peers: [ALICE] });
        expect(await history(bob, alice)).toEqual([{ text: 'hello bob', mine: false, state: 'received' }]);
        expect([...(server.accounts.get(BOB)?.pending.values() ?? [])].flat()).toHaveLength(0);
        const reply = await run(bob, { kind: 'send', to: 'alice_dm', text: 'hi alice', photoSet: null, photos: [], clientId: crypto.randomUUID() });
        expect(reply).toMatchObject({ state: 'sent' });
        await run(alice, { kind: 'receive' });
        expect((await history(alice, bob)).map((message) => message.text)).toEqual(['hello bob', 'hi alice']);
    });

    it('keeps nothing readable in the device store', async () => {
        const { alice, bob } = await pair();
        await run(alice, { kind: 'send', to: 'bob_dm', text: 'a private sentence 42', photoSet: null, photos: [], clientId: crypto.randomUUID() });
        for (const row of alice.backend.raw()) {
            expect(new TextDecoder().decode(row.ct).includes('private sentence')).toBe(false);
            expect(row.id.includes('private')).toBe(false);
        }
        expect(bob.backend.size()).toBeGreaterThan(0);
    });

    it('sends again to the current devices after the server reports that they changed', async () => {
        const { server, alice } = await pair();
        server.devicesChangedOnce = true;
        const sent = await run(alice, { kind: 'send', to: 'bob_dm', text: 'second try', photoSet: null, photos: [], clientId: crypto.randomUUID() });
        expect(sent).toMatchObject({ state: 'sent' });
        expect(server.log.filter((line) => line.endsWith('POST /j/dm/send'))).toHaveLength(2);
    });

    it('shows a message whose franking commitment does not match as unreadable and still acknowledges it', async () => {
        const { server, alice, bob } = await pair();
        server.tamperFrank = true;
        await run(alice, { kind: 'send', to: 'bob_dm', text: 'cannot be reported', photoSet: null, photos: [], clientId: crypto.randomUUID() });
        await run(bob, { kind: 'receive' });
        expect(await history(bob, alice)).toEqual([{ text: null, mine: false, state: 'unreadable' }]);
        expect([...(server.accounts.get(BOB)?.pending.values() ?? [])].flat()).toHaveLength(0);
    });

    it('builds report items only from received messages, with their franking openings', async () => {
        const { alice, bob } = await pair();
        await run(alice, { kind: 'send', to: 'bob_dm', text: 'report me', photoSet: null, photos: [], clientId: crypto.randomUUID() });
        await run(bob, { kind: 'receive' });
        const listed = await run(bob, { kind: 'history', peer: ALICE, with: 'alice_dm' });
        const id = listed.kind === 'history' ? (listed.messages[0]?.id ?? '') : '';
        const report = await run(bob, { kind: 'report', peer: ALICE, ids: [id] });
        expect(report.kind === 'report' ? report.items.map((item) => [item.seq, item.fk.length, item.c_f.length]) : null).toEqual([[1, 43, 43]]);
        const own = await run(alice, { kind: 'history', peer: BOB, with: 'bob_dm' });
        const ownId = own.kind === 'history' ? (own.messages[0]?.id ?? '') : '';
        await expect(run(alice, { kind: 'report', peer: BOB, ids: [ownId] })).rejects.toMatchObject({ code: 'dm_report_empty' });
    });

    it('notices a changed identity and pauses sending to a verified contact until the new number is confirmed', async () => {
        const { server, alice } = await pair();
        await run(alice, { kind: 'verify', with: 'bob_dm' });
        const bobAccount = server.accounts.get(BOB);
        if (bobAccount?.identity === null || bobAccount === undefined) {
            throw new Error('no identity');
        }
        const stranger = await person(server, '99999999-9999-4999-8999-999999999999', 'stranger_dm');
        await run(stranger, { kind: 'setup' });
        const strangerIdentity = server.accounts.get(stranger.user)?.identity;
        const swapped = JSON.parse(new TextDecoder().decode(Uint8Array.from(atob((strangerIdentity?.dxid ?? '').replaceAll('-', '+').replaceAll('_', '/')), (char) => char.charCodeAt(0)))) as Record<string, unknown>;
        bobAccount.identity.dxid = encodeBase64Url(new TextEncoder().encode(JSON.stringify({ ...swapped, user: BOB.replaceAll('-', '') })));
        const decode = (text: string): Record<string, unknown> => JSON.parse(new TextDecoder().decode(Uint8Array.from(atob(text.replaceAll('-', '+').replaceAll('_', '/') + '='.repeat((4 - (text.length % 4)) % 4)), (char) => char.charCodeAt(0)))) as Record<string, unknown>;
        bobAccount.identity.roster = encodeBase64Url(new TextEncoder().encode(JSON.stringify({ ...decode(bobAccount.identity.roster ?? ''), sig: swapped['aik'] })));
        await expect(run(alice, { kind: 'send', to: 'bob_dm', text: 'paused', photoSet: null, photos: [], clientId: crypto.randomUUID() })).rejects.toMatchObject({ code: 'dm_paused' });
        const safety = await run(alice, { kind: 'safety', with: 'bob_dm' });
        expect(safety).toMatchObject({ kind: 'safety', changed: true });
        await run(alice, { kind: 'confirm', with: 'bob_dm' });
        const after = await run(alice, { kind: 'safety', with: 'bob_dm' });
        expect(after).toMatchObject({ verified: true, changed: false });
    });

    it('refuses to work without the keyring session key', async () => {
        const server = fakeDmServer();
        const alice = await person(server, ALICE, 'alice_dm');
        await expect(runDmTask({ ...alice.context, vaultKey: () => Promise.resolve(null) }, alice.vault, { kind: 'setup' }, 'alice_dm')).rejects.toMatchObject({ code: 'dm_locked' });
    });
});
