import { field, queryAll } from './dom';
import { t } from './i18n';

export const PASSWORD_MIN_CHARS = 10;
export const PASSWORD_MAX_CHARS = 128;
export const ONE_TIME_CODE_MAX_CHARS = 64;

export type PasswordProblem = 'too_short' | 'too_long' | 'invalid' | 'is_username';

const CONTROL = /[\p{Cc}\u2028\u2029]/u;
const WHITESPACE = /\s+/gu;
const boundCodes = new WeakSet<HTMLInputElement>();
const boundForms = new WeakSet<HTMLFormElement>();

export function codePoints(text: string): number {
    let count = 0;
    for (let i = 0; i < text.length; i += 1) {
        const unit = text.charCodeAt(i);
        if (unit >= 0xd800 && unit <= 0xdbff && i + 1 < text.length) {
            const next = text.charCodeAt(i + 1);
            if (next >= 0xdc00 && next <= 0xdfff) {
                i += 1;
            }
        }
        count += 1;
    }
    return count;
}

export function passwordProblem(password: string, username: string): PasswordProblem | null {
    if (password === '') {
        return null;
    }
    if (CONTROL.test(password)) {
        return 'invalid';
    }
    const length = codePoints(password);
    if (length < PASSWORD_MIN_CHARS) {
        return 'too_short';
    }
    if (length > PASSWORD_MAX_CHARS) {
        return 'too_long';
    }
    const name = username.trim().toLowerCase();
    if (name !== '' && password.toLowerCase() === name) {
        return 'is_username';
    }
    return null;
}

export function describeProblem(problem: PasswordProblem): string {
    switch (problem) {
        case 'too_short':
            return t('passwordTooShort', { limit: PASSWORD_MIN_CHARS });
        case 'too_long':
            return t('passwordTooLong', { limit: PASSWORD_MAX_CHARS });
        case 'invalid':
            return t('passwordInvalid');
        case 'is_username':
            return t('passwordIsUsername');
    }
}

export function cleanOneTimeCode(value: string, limit: number): string {
    const cleaned = value.replace(WHITESPACE, '');
    const max = limit > 0 ? Math.min(limit, ONE_TIME_CODE_MAX_CHARS) : ONE_TIME_CODE_MAX_CHARS;
    return cleaned.length > max ? cleaned.slice(0, max) : cleaned;
}

function bindOneTimeCode(input: HTMLInputElement): void {
    if (boundCodes.has(input)) {
        return;
    }
    boundCodes.add(input);
    const clean = (): void => {
        const before = input.value;
        const cleaned = cleanOneTimeCode(before, input.maxLength);
        if (cleaned === before) {
            return;
        }
        const caret = input.selectionStart ?? before.length;
        input.value = cleaned;
        const position = Math.min(cleaned.length, before.slice(0, caret).replace(WHITESPACE, '').length);
        try {
            input.setSelectionRange(position, position);
        } catch {
            return;
        }
    };
    input.addEventListener('input', (event) => {
        if (event instanceof InputEvent && event.isComposing) {
            return;
        }
        clean();
    });
    input.addEventListener('compositionend', clean);
    clean();
}

function bindPasswordChecks(form: HTMLFormElement, me: string): void {
    const password = form.querySelector('input[type=password][data-account-password="new"]');
    if (!(password instanceof HTMLInputElement) || boundForms.has(form)) {
        return;
    }
    boundForms.add(form);
    const repeat = form.querySelector('input[type=password][data-account-password="repeat"]');
    const confirmation = repeat instanceof HTMLInputElement ? repeat : null;
    const username = field(form, 'username', HTMLInputElement);
    const check = (): void => {
        const problem = passwordProblem(password.value, username?.value ?? me);
        password.setCustomValidity(problem === null ? '' : describeProblem(problem));
        if (confirmation !== null) {
            confirmation.setCustomValidity(confirmation.value !== '' && confirmation.value !== password.value ? t('passwordMismatch') : '');
        }
    };
    password.addEventListener('input', check);
    confirmation?.addEventListener('input', check);
    username?.addEventListener('input', check);
    form.addEventListener('reset', () => {
        setTimeout(check, 0);
    });
    check();
}

export function bindOneTimeCodes(root: ParentNode): void {
    for (const input of queryAll(root, 'input[autocomplete="one-time-code"]', HTMLInputElement)) {
        bindOneTimeCode(input);
    }
}

export function bindAccountForms(root: ParentNode, me = ''): void {
    bindOneTimeCodes(root);
    for (const form of queryAll(root, 'form', HTMLFormElement)) {
        bindPasswordChecks(form, me);
    }
}
