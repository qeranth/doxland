export const STRUCTURE_CODES = ['too_large', 'truncated', 'magic', 'version', 'kind', 'mode', 'kdf', 'chain', 'random', 'size', 'field', 'trailing', 'encoding', 'variant'] as const;
export const INPUT_CODES = ['content', 'title', 'syntax', 'expiry', 'comment', 'passphrase', 'passphrase_short', 'params', 'username', 'password', 'photo', 'manifest'] as const;
export const FLOW_CODES = ['link', 'key_missing', 'passphrase_required', 'memory', 'history', 'expired', 'entropy'] as const;
export const CLIENT_CODES = ['unsupported'] as const;

export type StructureCode = (typeof STRUCTURE_CODES)[number];
export type InputCode = (typeof INPUT_CODES)[number];
export type FlowCode = (typeof FLOW_CODES)[number];
export type InternalCode = StructureCode | InputCode | FlowCode | 'decrypt' | (typeof CLIENT_CODES)[number];

export const PUBLIC_CLASSES = ['failed', 'no_key', 'bad_link', 'need_passphrase', 'bad_input', 'no_memory', 'expired', 'unavailable'] as const;
export type PublicClass = (typeof PUBLIC_CLASSES)[number];

const ALL_CODES: ReadonlySet<string> = new Set<string>([...STRUCTURE_CODES, ...INPUT_CODES, ...FLOW_CODES, ...CLIENT_CODES, 'decrypt']);
const INPUTS: ReadonlySet<string> = new Set<string>(INPUT_CODES);

export function isInternalCode(value: unknown): value is InternalCode {
    return typeof value === 'string' && ALL_CODES.has(value);
}

export function isInputCode(value: InternalCode): value is InputCode {
    return INPUTS.has(value);
}

export function isPublicClass(value: unknown): value is PublicClass {
    return typeof value === 'string' && (PUBLIC_CLASSES as readonly string[]).includes(value);
}

export function publicClass(code: InternalCode): PublicClass {
    if (isInputCode(code)) {
        return 'bad_input';
    }
    switch (code) {
        case 'link':
            return 'bad_link';
        case 'key_missing':
            return 'no_key';
        case 'passphrase_required':
            return 'need_passphrase';
        case 'memory':
            return 'no_memory';
        case 'expired':
            return 'expired';
        case 'entropy':
        case 'unsupported':
            return 'unavailable';
        default:
            return 'failed';
    }
}

export class E2eFailure extends Error {
    constructor(readonly code: InternalCode) {
        super(code);
        this.name = 'E2eFailure';
    }

    get publicClass(): PublicClass {
        return publicClass(this.code);
    }
}

export function failureOf(error: unknown, fallback: InternalCode): E2eFailure {
    if (error instanceof E2eFailure) {
        return error;
    }
    if (error instanceof Error && isInternalCode(error.message)) {
        return new E2eFailure(error.message);
    }
    return new E2eFailure(fallback);
}

export function fail(code: InternalCode): never {
    throw new E2eFailure(code);
}
