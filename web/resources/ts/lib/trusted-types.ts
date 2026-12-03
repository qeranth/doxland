export interface TrustedScriptURLValue {
    toString(): string;
}

interface TrustedTypePolicy {
    createScriptURL(input: string): TrustedScriptURLValue;
}

interface TrustedTypePolicyFactory {
    createPolicy(name: string, rules: { createScriptURL(input: string): string }): TrustedTypePolicy;
}

const POLICY_NAME = 'doxland';
const SCRIPT_PATH_PREFIX = '/build/assets/';
const SCRIPT_PATH = /^\/build\/assets\/[A-Za-z0-9._-]+\.js$/;

let policy: TrustedTypePolicy | null = null;
let attempted = false;
const workerBlobs = new Set<string>();

export function allowWorkerBlob(url: string): () => void {
    workerBlobs.add(url);
    return () => {
        workerBlobs.delete(url);
    };
}

export function validateScriptUrl(input: string, origin: string): string {
    if (input.startsWith('blob:')) {
        if (workerBlobs.has(input) && new URL(input).origin === origin) {
            return input;
        }
        throw new TypeError('script url rejected');
    }
    const url = new URL(input, origin);
    if (url.origin !== origin || url.username !== '' || url.password !== '' || url.search !== '' || url.hash !== '') {
        throw new TypeError('script url rejected');
    }
    if (!url.pathname.startsWith(SCRIPT_PATH_PREFIX) || !SCRIPT_PATH.test(url.pathname)) {
        throw new TypeError('script url rejected');
    }
    return url.href;
}

function factory(): TrustedTypePolicyFactory | null {
    const candidate: unknown = Reflect.get(globalThis, 'trustedTypes');
    if (typeof candidate !== 'object' || candidate === null) {
        return null;
    }
    const create: unknown = Reflect.get(candidate, 'createPolicy');
    if (typeof create !== 'function') {
        return null;
    }
    return {
        createPolicy: (name, rules) => {
            const created: unknown = Reflect.apply(create, candidate, [name, rules]);
            if (typeof created !== 'object' || created === null) {
                throw new TypeError('policy unavailable');
            }
            const createScriptURL: unknown = Reflect.get(created, 'createScriptURL');
            if (typeof createScriptURL !== 'function') {
                throw new TypeError('policy unavailable');
            }
            return {
                createScriptURL: (input: string): TrustedScriptURLValue => {
                    const value: unknown = Reflect.apply(createScriptURL, created, [input]);
                    if (typeof value !== 'object' || value === null) {
                        throw new TypeError('policy unavailable');
                    }
                    return value;
                },
            };
        },
    };
}

export function installPolicy(): void {
    if (attempted) {
        return;
    }
    attempted = true;
    const tt = factory();
    if (tt === null) {
        return;
    }
    try {
        policy = tt.createPolicy(POLICY_NAME, {
            createScriptURL: (input: string): string => validateScriptUrl(input, location.origin),
        });
    } catch {
        policy = null;
    }
}

function hasTrustedTypes(): boolean {
    return factory() !== null;
}

export function trustedScriptUrl(input: string): TrustedScriptURLValue | string {
    installPolicy();
    if (policy !== null) {
        return policy.createScriptURL(input);
    }
    if (hasTrustedTypes()) {
        throw new TypeError('policy unavailable');
    }
    return validateScriptUrl(input, location.origin);
}
