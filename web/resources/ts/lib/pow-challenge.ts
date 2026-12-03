export type PowScope = 'paste' | 'report' | 'register';

export interface Challenge {
    readonly raw: string;
    readonly scope: PowScope;
    readonly bits: number;
    readonly exp: number;
}

export const POW_LIFETIME_SECONDS = 600;

const PATTERN = /^v1\.(paste|report|register)\.(1[6-9]|2[0-4])\.([1-9][0-9]{9})\.[A-Za-z0-9_-]{22}\.[A-Za-z0-9_-]{43}$/;

export function isPowScope(value: string): value is PowScope {
    return value === 'paste' || value === 'report' || value === 'register';
}

export function parseChallenge(raw: string): Challenge | null {
    const match = PATTERN.exec(raw);
    if (match === null) {
        return null;
    }
    const scope = match[1] ?? '';
    if (!isPowScope(scope)) {
        return null;
    }
    return { raw, scope, bits: Number(match[2]), exp: Number(match[3]) };
}
