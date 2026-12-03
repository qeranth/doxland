import { decodeBase64Url, encodeBase64Url } from './base64url';
import { field, query, queryAll } from './dom';
import { t } from './i18n';

export const MAX_RESPONSE_CHARS = 16_384;
export const CHALLENGE_LIFETIME_MS = 290_000;
const PURPOSES = ['register', 'login', 'second-factor', 'reauth', 'step-up'] as const;
const ALGORITHMS = [-8, -7, -257];
const TRANSPORTS = ['usb', 'nfc', 'ble', 'internal', 'hybrid'] as const;
const RESIDENT_KEYS = ['discouraged', 'preferred', 'required'] as const;
const RP_ID = /^(?=.{1,253}$)[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)*$/;
const MAX_CREDENTIALS = 64;
const MAX_CREDENTIAL_ID_BYTES = 1023;

export type Purpose = (typeof PURPOSES)[number];

export interface PasskeyEnvironment {
    readonly now: () => number;
    readonly loadedAt: number;
    readonly create: (options: CredentialCreationOptions) => Promise<Credential | null>;
    readonly get: (options: CredentialRequestOptions) => Promise<Credential | null>;
    readonly supported: () => boolean;
}

type Fields = Readonly<Record<string, unknown>>;

function record(value: unknown): Fields | null {
    return typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Fields) : null;
}

function text(value: unknown, max: number): value is string {
    return typeof value === 'string' && value.length >= 1 && value.length <= max;
}

function binary(value: unknown, min: number, max: number): ArrayBuffer | null {
    if (typeof value !== 'string' || value.length > Math.ceil((max * 4) / 3)) {
        return null;
    }
    const bytes = decodeBase64Url(value);
    return bytes === null || bytes.length < min || bytes.length > max ? null : bytes.buffer;
}

function transports(value: unknown): AuthenticatorTransport[] | null {
    if (value === undefined) {
        return [];
    }
    if (!Array.isArray(value) || value.length > TRANSPORTS.length) {
        return null;
    }
    const out: AuthenticatorTransport[] = [];
    for (const item of value) {
        const known = TRANSPORTS.find((transport) => transport === item);
        if (known === undefined) {
            return null;
        }
        out.push(known);
    }
    return out;
}

function descriptors(value: unknown): PublicKeyCredentialDescriptor[] | null {
    if (value === undefined) {
        return [];
    }
    if (!Array.isArray(value) || value.length > MAX_CREDENTIALS) {
        return null;
    }
    const out: PublicKeyCredentialDescriptor[] = [];
    for (const item of value) {
        const fields = record(item);
        const id = fields === null ? null : binary(fields['id'], 16, MAX_CREDENTIAL_ID_BYTES);
        const kinds = fields === null ? null : transports(fields['transports']);
        if (fields === null || fields['type'] !== 'public-key' || id === null || kinds === null) {
            return null;
        }
        out.push(kinds.length === 0 ? { type: 'public-key', id } : { type: 'public-key', id, transports: kinds });
    }
    return out;
}

function timeout(value: unknown): number | null {
    return typeof value === 'number' && Number.isSafeInteger(value) && value >= 1000 && value <= 600_000 ? value : null;
}

export function creationOptions(value: unknown, passwordless: boolean): PublicKeyCredentialCreationOptions | null {
    const fields = record(value);
    const rp = record(fields?.['rp']);
    const user = record(fields?.['user']);
    const selection = record(fields?.['authenticatorSelection']);
    if (fields === null || rp === null || user === null || selection === null) {
        return null;
    }
    const challenge = binary(fields['challenge'], 16, 64);
    const userId = binary(user['id'], 1, 64);
    const wait = timeout(fields['timeout']);
    const exclude = descriptors(fields['excludeCredentials']);
    const params = fields['pubKeyCredParams'];
    if (
        challenge === null ||
        userId === null ||
        wait === null ||
        exclude === null ||
        typeof rp['id'] !== 'string' ||
        !RP_ID.test(rp['id']) ||
        !text(rp['name'], 64) ||
        !text(user['name'], 64) ||
        !text(user['displayName'], 64) ||
        fields['attestation'] !== 'none' ||
        selection['userVerification'] !== 'required' ||
        !RESIDENT_KEYS.some((key) => key === selection['residentKey']) ||
        !Array.isArray(params) ||
        params.length === 0 ||
        params.length > ALGORITHMS.length
    ) {
        return null;
    }
    const algorithms: PublicKeyCredentialParameters[] = [];
    for (const item of params) {
        const entry = record(item);
        const alg = entry?.['alg'];
        if (entry === null || entry['type'] !== 'public-key' || typeof alg !== 'number' || !ALGORITHMS.includes(alg)) {
            return null;
        }
        algorithms.push({ type: 'public-key', alg });
    }
    return {
        rp: { id: rp['id'], name: rp['name'] },
        user: { id: userId, name: user['name'], displayName: user['displayName'] },
        challenge,
        pubKeyCredParams: algorithms,
        timeout: wait,
        attestation: 'none',
        authenticatorSelection: { residentKey: passwordless ? 'required' : 'discouraged', requireResidentKey: passwordless, userVerification: 'required' },
        excludeCredentials: exclude,
        extensions: { credProps: true },
    };
}

export function requestOptions(value: unknown): PublicKeyCredentialRequestOptions | null {
    const fields = record(value);
    if (fields === null) {
        return null;
    }
    const challenge = binary(fields['challenge'], 16, 64);
    const wait = timeout(fields['timeout']);
    const allow = descriptors(fields['allowCredentials']);
    if (challenge === null || wait === null || allow === null || typeof fields['rpId'] !== 'string' || !RP_ID.test(fields['rpId']) || fields['userVerification'] !== 'required') {
        return null;
    }
    return { challenge, rpId: fields['rpId'], timeout: wait, userVerification: 'required', allowCredentials: allow };
}

function b64(value: ArrayBuffer | ArrayBufferView | null | undefined): string | null {
    if (value === null || value === undefined) {
        return null;
    }
    const bytes = value instanceof ArrayBuffer ? new Uint8Array(value) : new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
    return encodeBase64Url(bytes);
}

function isPublicKeyCredential(value: Credential | null): value is PublicKeyCredential {
    return value !== null && typeof PublicKeyCredential === 'function' && value instanceof PublicKeyCredential && value.type === 'public-key';
}

export function registrationJson(credential: Credential | null): string | null {
    if (!isPublicKeyCredential(credential) || !(credential.response instanceof AuthenticatorAttestationResponse)) {
        return null;
    }
    const rawId = b64(credential.rawId);
    const clientData = b64(credential.response.clientDataJSON);
    const attestation = b64(credential.response.attestationObject);
    if (rawId === null || clientData === null || attestation === null || credential.id !== rawId) {
        return null;
    }
    const kinds = typeof credential.response.getTransports === 'function' ? transports(credential.response.getTransports()) : [];
    const extensions = credential.getClientExtensionResults();
    const rk = extensions.credProps?.rk;
    const body: Record<string, unknown> = {
        id: rawId,
        rawId,
        type: 'public-key',
        response: kinds === null || kinds.length === 0 ? { clientDataJSON: clientData, attestationObject: attestation } : { clientDataJSON: clientData, attestationObject: attestation, transports: kinds },
    };
    if (typeof rk === 'boolean') {
        body['clientExtensionResults'] = { credProps: { rk } };
    }
    const json = JSON.stringify(body);
    return json.length <= MAX_RESPONSE_CHARS ? json : null;
}

export function assertionJson(credential: Credential | null): string | null {
    if (!isPublicKeyCredential(credential) || !(credential.response instanceof AuthenticatorAssertionResponse)) {
        return null;
    }
    const rawId = b64(credential.rawId);
    const clientData = b64(credential.response.clientDataJSON);
    const authenticatorData = b64(credential.response.authenticatorData);
    const signature = b64(credential.response.signature);
    if (rawId === null || clientData === null || authenticatorData === null || signature === null || credential.id !== rawId) {
        return null;
    }
    const json = JSON.stringify({
        id: rawId,
        rawId,
        type: 'public-key',
        response: { clientDataJSON: clientData, authenticatorData, signature, userHandle: b64(credential.response.userHandle) },
    });
    return json.length <= MAX_RESPONSE_CHARS ? json : null;
}

function errorText(error: unknown): string {
    const name = error instanceof DOMException || error instanceof Error ? error.name : '';
    if (name === 'NotAllowedError' || name === 'AbortError') {
        return t('passkeyCancelled');
    }
    if (name === 'NotSupportedError' || name === 'SecurityError') {
        return t('passkeyUnsupported');
    }
    return t('passkeyFailed');
}

function readOptions(id: string): unknown {
    const node = document.getElementById(id);
    if (!(node instanceof HTMLScriptElement) || node.type !== 'application/json' || node.textContent.length > MAX_RESPONSE_CHARS * 4) {
        return undefined;
    }
    try {
        return JSON.parse(node.textContent);
    } catch {
        return undefined;
    }
}

function setStatus(node: HTMLElement | null, message: string): void {
    if (node !== null) {
        node.textContent = message;
    }
}

export const browserPasskeys: PasskeyEnvironment = {
    now: () => Date.now(),
    loadedAt: typeof performance === 'object' && performance.timeOrigin > 0 ? performance.timeOrigin : Date.now(),
    create: (options) => navigator.credentials.create(options),
    get: (options) => navigator.credentials.get(options),
    supported: () => typeof PublicKeyCredential === 'function' && typeof navigator === 'object' && typeof navigator.credentials === 'object' && globalThis.isSecureContext,
};

function isPurpose(value: string): value is Purpose {
    return (PURPOSES as readonly string[]).includes(value);
}

export function bindPasskeyForm(form: HTMLFormElement, env: PasskeyEnvironment): boolean {
    const purpose = form.dataset['passkey'] ?? '';
    const button = query(form, '[data-passkey-start]', HTMLButtonElement);
    const target = field(form, 'passkey_response', HTMLInputElement);
    const status = query(form, '[data-passkey-status]', HTMLElement);
    if (!isPurpose(purpose) || button === null || target === null || target.type !== 'hidden') {
        return false;
    }
    target.value = '';
    setStatus(status, t('passkeyStart'));
    let busy = false;
    button.addEventListener('click', (event) => {
        event.preventDefault();
        if (busy) {
            return;
        }
        if (env.now() - env.loadedAt > CHALLENGE_LIFETIME_MS) {
            setStatus(status, t('passkeyExpired'));
            return;
        }
        if (purpose === 'register' && !form.reportValidity()) {
            return;
        }
        const raw = readOptions('doxland-passkey-options');
        const passwordless = query(form, 'input[type=checkbox][data-passkey-passwordless]', HTMLInputElement)?.checked ?? false;
        const creation = purpose === 'register' ? creationOptions(raw, passwordless) : null;
        const request = purpose === 'register' ? null : requestOptions(raw);
        if (creation === null && request === null) {
            setStatus(status, t('passkeyFailed'));
            return;
        }
        busy = true;
        button.disabled = true;
        setStatus(status, t('passkeyWorking'));
        const ceremony = creation !== null ? env.create({ publicKey: creation }).then(registrationJson) : request !== null ? env.get({ publicKey: request }).then(assertionJson) : Promise.resolve(null);
        ceremony.then(
            (json) => {
                busy = false;
                button.disabled = false;
                if (json === null) {
                    setStatus(status, t('passkeyFailed'));
                    return;
                }
                target.value = json;
                setStatus(status, t('passkeyDone'));
                form.requestSubmit();
            },
            (error: unknown) => {
                busy = false;
                button.disabled = false;
                target.value = '';
                setStatus(status, errorText(error));
            },
        );
    });
    return true;
}

export function bindStepUp(form: HTMLFormElement, env: PasskeyEnvironment): boolean {
    const islandId = form.dataset['passkeyStepup'] ?? '';
    const button = query(form, '[data-stepup-start]', HTMLButtonElement);
    const target = field(form, 'stepup_response', HTMLInputElement);
    const status = query(form, '[data-stepup-status]', HTMLElement);
    const code = field(form, 'code', HTMLInputElement);
    if (!/^doxland-stepup[a-z-]*-options$/.test(islandId) || button === null || target === null || target.type !== 'hidden') {
        return false;
    }
    target.value = '';
    for (const panel of queryAll(form, '[data-stepup-panel]', HTMLElement)) {
        panel.hidden = false;
    }
    button.hidden = false;
    code?.addEventListener('input', () => {
        if (code.value !== '') {
            target.value = '';
        }
    });
    let busy = false;
    button.addEventListener('click', (event) => {
        event.preventDefault();
        if (busy) {
            return;
        }
        if (env.now() - env.loadedAt > CHALLENGE_LIFETIME_MS) {
            setStatus(status, t('passkeyExpired'));
            return;
        }
        const request = requestOptions(readOptions(islandId));
        if (request === null) {
            setStatus(status, t('passkeyFailed'));
            return;
        }
        busy = true;
        button.disabled = true;
        setStatus(status, t('passkeyWorking'));
        env.get({ publicKey: request })
            .then(assertionJson)
            .then(
                (json) => {
                    busy = false;
                    button.disabled = false;
                    if (json === null) {
                        setStatus(status, t('passkeyFailed'));
                        return;
                    }
                    target.value = json;
                    if (code !== null) {
                        code.value = '';
                    }
                    setStatus(status, t('passkeyStepUpDone'));
                },
                (error: unknown) => {
                    busy = false;
                    button.disabled = false;
                    target.value = '';
                    setStatus(status, errorText(error));
                },
            );
    });
    return true;
}

export function bindPasskeys(root: ParentNode, env: PasskeyEnvironment = browserPasskeys): number {
    if (!env.supported()) {
        for (const status of queryAll(root, '[data-passkey-status]', HTMLElement)) {
            status.textContent = t('passkeyUnsupported');
        }
        return 0;
    }
    let bound = 0;
    for (const form of queryAll(root, 'form[data-passkey]', HTMLFormElement)) {
        if (bindPasskeyForm(form, env)) {
            bound += 1;
        }
    }
    for (const form of queryAll(root, 'form[data-passkey-stepup]', HTMLFormElement)) {
        if (bindStepUp(form, env)) {
            bound += 1;
        }
    }
    if (bound > 0) {
        for (const panel of queryAll(root, '[data-passkey-panel]', HTMLElement)) {
            panel.hidden = false;
        }
    }
    return bound;
}
