import { beforeEach, describe, expect, it, vi } from 'vitest';

import { mount, need } from '../test/dom';
import { until } from '../test/e2e-worker';
import { encodeBase64Url } from './base64url';
import { assertionJson, bindPasskeys, CHALLENGE_LIFETIME_MS, creationOptions, registrationJson, requestOptions, type PasskeyEnvironment } from './passkey';

const CHALLENGE = encodeBase64Url(new Uint8Array(32).fill(7));
const HANDLE = encodeBase64Url(new Uint8Array(32).fill(9));
const CREDENTIAL = encodeBase64Url(new Uint8Array(20).fill(3));

const CREATION = {
    rp: { id: 'localhost', name: 'doxland' },
    user: { id: HANDLE, name: 'alice', displayName: 'alice' },
    challenge: CHALLENGE,
    pubKeyCredParams: [
        { type: 'public-key', alg: -8 },
        { type: 'public-key', alg: -7 },
        { type: 'public-key', alg: -257 },
    ],
    timeout: 120000,
    attestation: 'none',
    authenticatorSelection: { residentKey: 'discouraged', userVerification: 'required' },
    excludeCredentials: [{ type: 'public-key', id: CREDENTIAL, transports: ['internal'] }],
    extensions: { credProps: true },
};

const REQUEST = { challenge: CHALLENGE, rpId: 'localhost', timeout: 120000, userVerification: 'required', allowCredentials: [{ type: 'public-key', id: CREDENTIAL }] };

class FakeAttestation {
    readonly clientDataJSON = new Uint8Array([1, 2, 3]).buffer;
    readonly attestationObject = new Uint8Array([4, 5, 6]).buffer;
    getTransports(): string[] {
        return ['internal', 'hybrid'];
    }
}

class FakeAssertion {
    readonly clientDataJSON = new Uint8Array([1]).buffer;
    readonly authenticatorData = new Uint8Array([2]).buffer;
    readonly signature = new Uint8Array([3]).buffer;
    readonly userHandle = new Uint8Array(32).fill(9).buffer;
}

class FakeCredential {
    readonly type = 'public-key';
    readonly rawId = new Uint8Array(20).fill(3).buffer;
    readonly id = CREDENTIAL;
    constructor(
        readonly response: FakeAttestation | FakeAssertion,
        private readonly rk: boolean | undefined,
    ) {}
    getClientExtensionResults(): AuthenticationExtensionsClientOutputs {
        return this.rk === undefined ? {} : { credProps: { rk: this.rk } };
    }
}

function island(id: string, value: unknown): string {
    return `<script type="application/json" id="${id}">${JSON.stringify(value)}</script>`;
}

function env(overrides: Partial<PasskeyEnvironment> = {}): PasskeyEnvironment {
    return {
        now: () => 1000,
        loadedAt: 1000,
        create: () => Promise.resolve(new FakeCredential(new FakeAttestation(), true) as unknown as Credential),
        get: () => Promise.resolve(new FakeCredential(new FakeAssertion(), undefined) as unknown as Credential),
        supported: () => true,
        ...overrides,
    };
}

beforeEach(() => {
    vi.stubGlobal('PublicKeyCredential', FakeCredential);
    vi.stubGlobal('AuthenticatorAttestationResponse', FakeAttestation);
    vi.stubGlobal('AuthenticatorAssertionResponse', FakeAssertion);
});

describe('options islands', () => {
    it('turn base64url members into buffers and set the resident key from the passwordless box', () => {
        const options = creationOptions(CREATION, true);
        expect(options?.authenticatorSelection).toEqual({ residentKey: 'required', requireResidentKey: true, userVerification: 'required' });
        expect(new Uint8Array(options?.challenge as ArrayBuffer)).toEqual(new Uint8Array(32).fill(7));
        expect(options?.excludeCredentials?.[0]?.transports).toEqual(['internal']);
        expect(creationOptions(CREATION, false)?.authenticatorSelection?.residentKey).toBe('discouraged');
        expect(requestOptions(REQUEST)?.allowCredentials?.length).toBe(1);
        expect(requestOptions({ ...REQUEST, allowCredentials: [] })?.allowCredentials).toEqual([]);
    });

    it('refuse anything unexpected', () => {
        for (const value of [
            { ...CREATION, attestation: 'direct' },
            { ...CREATION, challenge: 'AA' },
            { ...CREATION, rp: { id: 'Evil.example:443', name: 'x' } },
            { ...CREATION, pubKeyCredParams: [{ type: 'public-key', alg: -65535 }] },
            { ...CREATION, authenticatorSelection: { residentKey: 'required', userVerification: 'preferred' } },
            { ...CREATION, excludeCredentials: [{ type: 'public-key', id: CREDENTIAL, transports: ['carrier-pigeon'] }] },
            { ...CREATION, timeout: 0 },
        ]) {
            expect(creationOptions(value, false)).toBeNull();
        }
        expect(requestOptions({ ...REQUEST, userVerification: 'discouraged' })).toBeNull();
        expect(requestOptions({ ...REQUEST, rpId: '127.0.0.1:21080' })).toBeNull();
        expect(requestOptions(null)).toBeNull();
    });
});

describe('response JSON', () => {
    it('has exactly the registration and assertion members of the server format', () => {
        const registration = JSON.parse(registrationJson(new FakeCredential(new FakeAttestation(), true) as unknown as Credential) ?? 'null') as Record<string, unknown>;
        expect(registration).toEqual({
            id: CREDENTIAL,
            rawId: CREDENTIAL,
            type: 'public-key',
            response: { clientDataJSON: 'AQID', attestationObject: 'BAUG', transports: ['internal', 'hybrid'] },
            clientExtensionResults: { credProps: { rk: true } },
        });
        const assertion = JSON.parse(assertionJson(new FakeCredential(new FakeAssertion(), undefined) as unknown as Credential) ?? 'null') as Record<string, unknown>;
        expect(assertion).toEqual({ id: CREDENTIAL, rawId: CREDENTIAL, type: 'public-key', response: { clientDataJSON: 'AQ', authenticatorData: 'Ag', signature: 'Aw', userHandle: HANDLE } });
        expect(registrationJson(new FakeCredential(new FakeAssertion(), undefined) as unknown as Credential)).toBeNull();
        expect(registrationJson(null)).toBeNull();
    });
});

describe('ceremonies', () => {
    it('registers once per click, fills the hidden field and submits', async () => {
        mount(
            `<div data-passkey-panel hidden>${island('doxland-passkey-options', CREATION)}<form method="post" action="/account/passkeys" data-passkey="register"><input type="hidden" name="passkey_response" value=""><input type="text" name="name" value="laptop" required><input type="checkbox" data-passkey-passwordless checked><button type="button" data-passkey-start>[ register ]</button><span data-passkey-status></span></form></div>`,
        );
        const create = vi.fn(() => Promise.resolve(new FakeCredential(new FakeAttestation(), true) as unknown as Credential));
        expect(bindPasskeys(document, env({ create }))).toBe(1);
        expect(need('[data-passkey-panel]', HTMLElement).hidden).toBe(false);
        const form = need('form', HTMLFormElement);
        const submitted: string[] = [];
        form.addEventListener('submit', (event) => {
            submitted.push(String(new FormData(form).get('passkey_response')));
            event.preventDefault();
        });
        need('[data-passkey-start]', HTMLButtonElement).click();
        need('[data-passkey-start]', HTMLButtonElement).click();
        await until(() => submitted.length > 0);
        expect(create).toHaveBeenCalledTimes(1);
        const options = create.mock.calls[0] as unknown as [CredentialCreationOptions];
        expect(options[0].publicKey?.authenticatorSelection?.residentKey).toBe('required');
        expect(JSON.parse(submitted[0] ?? '{}')).toMatchObject({ type: 'public-key', rawId: CREDENTIAL });
    });

    it('keeps the form usable and says so when the prompt is cancelled', async () => {
        mount(`${island('doxland-passkey-options', REQUEST)}<form method="post" data-passkey="login"><input type="hidden" name="passkey_response" value=""><button type="button" data-passkey-start>[ sign in ]</button><span data-passkey-status></span></form>`);
        const get = vi.fn(() => Promise.reject(new DOMException('no', 'NotAllowedError')));
        bindPasskeys(document, env({ get }));
        need('[data-passkey-start]', HTMLButtonElement).click();
        await until(() => need('[data-passkey-status]', HTMLElement).textContent.includes('cancelled'));
        expect(need('input[name=passkey_response]', HTMLInputElement).value).toBe('');
        expect(need('[data-passkey-start]', HTMLButtonElement).disabled).toBe(false);
    });

    it('refuses to start after the challenge has expired', () => {
        mount(`${island('doxland-passkey-options', REQUEST)}<form data-passkey="reauth"><input type="hidden" name="passkey_response"><button type="button" data-passkey-start>x</button><span data-passkey-status></span></form>`);
        const get = vi.fn();
        bindPasskeys(document, env({ get, now: () => 1000 + CHALLENGE_LIFETIME_MS + 1 }));
        need('[data-passkey-start]', HTMLButtonElement).click();
        expect(get).not.toHaveBeenCalled();
        expect(need('[data-passkey-status]', HTMLElement).textContent).toContain('too old');
    });

    it('runs a step-up assertion against its own island and clears the code field', async () => {
        mount(
            `${island('doxland-stepup-delete-options', REQUEST)}<form method="post" data-passkey-stepup="doxland-stepup-delete-options"><input type="text" name="code" value="123456"><input type="hidden" name="stepup_response" value=""><button type="button" data-stepup-start hidden>[ use a passkey ]</button><span data-stepup-status></span></form>`,
        );
        bindPasskeys(document, env());
        const button = need('[data-stepup-start]', HTMLButtonElement);
        expect(button.hidden).toBe(false);
        button.click();
        await until(() => need('input[name=stepup_response]', HTMLInputElement).value !== '');
        expect(need('input[name=code]', HTMLInputElement).value).toBe('');
        const code = need('input[name=code]', HTMLInputElement);
        code.value = '654321';
        code.dispatchEvent(new Event('input'));
        expect(need('input[name=stepup_response]', HTMLInputElement).value).toBe('');
    });

    it('leaves the panel hidden when the browser has no passkeys', () => {
        mount(`<div data-passkey-panel hidden><form data-passkey="login"><input type="hidden" name="passkey_response"><button type="button" data-passkey-start>x</button><span data-passkey-status></span></form></div>`);
        expect(bindPasskeys(document, env({ supported: () => false }))).toBe(0);
        expect(need('[data-passkey-panel]', HTMLElement).hidden).toBe(true);
    });
});
