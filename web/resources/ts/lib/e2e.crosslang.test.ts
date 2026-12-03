import { describe, expect, it } from 'vitest';

import browser from '../../../../cli/internal/e2e/testdata/browser-envelopes.json';
import cli from '../../../../cli/internal/e2e/testdata/cli-envelopes.json';
import { decodeBase64Url } from './base64url';
import { openV1, parseV1 } from './e2e';

interface FixtureCase {
    readonly name: string;
    readonly key: string;
    readonly passphrase: string | null;
    readonly plaintext: string;
    readonly envelope: string;
}

async function check(cases: readonly FixtureCase[]): Promise<void> {
    expect(cases.length).toBeGreaterThan(0);
    for (const item of cases) {
        const key = decodeBase64Url(item.key);
        expect(key?.length, item.name).toBe(32);
        const passphrase = item.passphrase === null ? null : new TextEncoder().encode(item.passphrase.normalize('NFC'));
        expect(await openV1(crypto.subtle, parseV1(item.envelope), key ?? new Uint8Array(), passphrase), item.name).toBe(item.plaintext);
    }
}

describe('cross-language v1 envelopes stay readable', () => {
    it('opens the envelopes made by the Go client', async () => {
        expect(cli.producer).toBe('go');
        await check(cli.cases);
    }, 30_000);

    it('opens the envelopes the round 2 browser client made', async () => {
        expect(browser.producer).toBe('typescript');
        await check(browser.cases);
    }, 30_000);
});
