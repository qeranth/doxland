import { isLanguage } from './intel-model';

export type Display = 'auto' | 'text' | 'code';

export interface HintDisplay {
    readonly display: Display;
    readonly syntax: string | null;
}

export const PLAIN_HINT = 'plain';
export const AUTO_HINT = 'auto';

export function displayOfHint(hint: string): HintDisplay {
    if (hint === PLAIN_HINT) {
        return { display: 'text', syntax: null };
    }
    return hint !== 'text' && isLanguage(hint) ? { display: 'code', syntax: hint } : { display: 'auto', syntax: null };
}

export function hintOf(display: string, syntax: string): string | null {
    if (display === 'text') {
        return PLAIN_HINT;
    }
    if (display !== 'code') {
        return AUTO_HINT;
    }
    if (syntax === 'auto') {
        return null;
    }
    return isLanguage(syntax) ? syntax : AUTO_HINT;
}
