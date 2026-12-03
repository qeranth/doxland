import { describe, expect, it, vi } from 'vitest';

import { installCatalog } from '../test/catalog';
import { flush, mount, need } from '../test/dom';
import { bindAccountForms, cleanOneTimeCode, codePoints, PASSWORD_MAX_CHARS, PASSWORD_MIN_CHARS, passwordProblem } from './account';
import { bindAdminForms } from './admin';
import { bindCounter } from './counter';

describe('byte and line counter', () => {
    it('counts UTF-8 bytes and lines and flags the limit', async () => {
        vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => {
            callback(0);
            return 1;
        });
        mount('<form><textarea name="content"></textarea></form>');
        const area = need('textarea', HTMLTextAreaElement);
        let limit = 10;
        const counter = bindCounter(area, () => limit);
        const output = need('[data-counter]', HTMLElement);
        expect(output.textContent).toBe('');
        expect(output.hidden).toBe(true);
        area.value = 'şş\nab';
        area.dispatchEvent(new Event('input', { bubbles: true }));
        await flush();
        expect(output.textContent).toBe('');
        area.value = 'şşş\nab';
        area.dispatchEvent(new Event('input', { bubbles: true }));
        await flush();
        expect(output.textContent).toBe('1 left');
        expect(output.hidden).toBe(false);
        limit = 4;
        counter.update();
        expect(output.textContent).toBe('[!] 5 too many');
        expect(output.classList.contains('over')).toBe(true);
    });

    it('speaks Turkish on Turkish pages', () => {
        installCatalog('tr');
        mount('<form><textarea name="content">abcd</textarea></form>');
        bindCounter(need('textarea', HTMLTextAreaElement), () => 5);
        expect(need('[data-counter]', HTMLElement).textContent).toBe('1 kaldı');
    });
});

describe('account helpers', () => {
    const newPasswordForm = '<form><input name="username"><input type="password" data-account-password="new" autocomplete="new-password"><input type="password" data-account-password="repeat" autocomplete="new-password"></form>';

    it('flags mismatched confirmations', () => {
        mount(newPasswordForm);
        bindAccountForms(document);
        const password = need('input[data-account-password=new]', HTMLInputElement);
        const confirmation = need('input[data-account-password=repeat]', HTMLInputElement);
        password.value = 'long enough pass';
        password.dispatchEvent(new Event('input'));
        confirmation.value = 'long enough pasS';
        confirmation.dispatchEvent(new Event('input'));
        expect(confirmation.validationMessage).toBe("the passwords don't match.");
        confirmation.value = 'long enough pass';
        confirmation.dispatchEvent(new Event('input'));
        expect(confirmation.validationMessage).toBe('');
    });

    it('applies the Argon2id policy in characters, not bytes', () => {
        mount(newPasswordForm);
        bindAccountForms(document);
        const password = need('input[data-account-password=new]', HTMLInputElement);
        const set = (value: string): string => {
            password.value = value;
            password.dispatchEvent(new Event('input'));
            return password.validationMessage;
        };
        expect(set('ş'.repeat(PASSWORD_MAX_CHARS))).toBe('');
        expect(set('ş'.repeat(PASSWORD_MAX_CHARS + 1))).toBe('use at most 128 characters.');
        expect(set('😀'.repeat(PASSWORD_MAX_CHARS))).toBe('');
        expect(set('😀'.repeat(PASSWORD_MIN_CHARS - 1))).toBe('use at least 10 characters.');
        expect(set('tab\there and more')).toBe('the password holds characters that are not allowed.');
        expect(set('')).toBe('');
    });

    it('refuses the username as password, also after the username changes', () => {
        mount(newPasswordForm);
        bindAccountForms(document);
        const username = need('input[name=username]', HTMLInputElement);
        const password = need('input[data-account-password=new]', HTMLInputElement);
        password.value = 'Mert_Codes_1';
        password.dispatchEvent(new Event('input'));
        expect(password.validationMessage).toBe('');
        username.value = 'mert_codes_1';
        username.dispatchEvent(new Event('input'));
        expect(password.validationMessage).toBe("the password can't be your username.");
    });

    it('leaves sign-in forms alone and binds every form once', () => {
        mount('<form><input type="password" data-account-password autocomplete="current-password"></form>');
        bindAccountForms(document);
        const current = need('input[data-account-password]', HTMLInputElement);
        current.value = 'short';
        current.dispatchEvent(new Event('input'));
        expect(current.validationMessage).toBe('');

        mount(newPasswordForm);
        bindAccountForms(document);
        bindAccountForms(document);
        const password = need('input[data-account-password=new]', HTMLInputElement);
        const seen = vi.fn();
        password.addEventListener('input', seen);
        password.value = 'short';
        password.dispatchEvent(new Event('input'));
        expect(seen).toHaveBeenCalledTimes(1);
        expect(password.validationMessage).toBe('use at least 10 characters.');
    });

    it('classifies passwords like the server policy', () => {
        expect(passwordProblem('', 'alice')).toBeNull();
        expect(passwordProblem('a'.repeat(9), '')).toBe('too_short');
        expect(passwordProblem('a'.repeat(129), '')).toBe('too_long');
        expect(passwordProblem('line\u2028break!!', '')).toBe('invalid');
        expect(passwordProblem('ALICE_0123', 'alice_0123')).toBe('is_username');
        expect(passwordProblem('correct horse battery', 'alice_0123')).toBeNull();
        expect(codePoints('a😀b')).toBe(3);
        expect(codePoints('\ud83d')).toBe(1);
    });

    it('strips spaces from pasted one-time codes and keeps the caret', () => {
        mount('<input name="code" autocomplete="one-time-code" maxlength="12">');
        bindAccountForms(document);
        const input = need('input', HTMLInputElement);
        input.value = ' 123 456 ';
        input.setSelectionRange(5, 5);
        input.dispatchEvent(new Event('input'));
        expect(input.value).toBe('123456');
        expect(input.selectionStart).toBe(3);
        input.value = '1234 5678 9012 3456';
        input.dispatchEvent(new Event('input'));
        expect(input.value).toBe('123456789012');
        expect(cleanOneTimeCode('a b\tc\nd', 0)).toBe('abcd');
        expect(cleanOneTimeCode('x'.repeat(100), 0)).toHaveLength(64);
    });
});

describe('admin helpers', () => {
    it('shows the characters left in limited fields', () => {
        mount('<form method="post"><textarea id="reason" name="reason" maxlength="500" aria-describedby="reason-hint"></textarea></form>');
        bindAdminForms(document);
        bindAdminForms(document);
        const area = need('textarea', HTMLTextAreaElement);
        expect(document.querySelectorAll('small.hint')).toHaveLength(1);
        const output = need('small.hint', HTMLElement);
        expect(output.textContent).toBe('500 characters left');
        expect(output.id).toBe('reason-remaining');
        expect(output.getAttribute('aria-live')).toBe('polite');
        expect(area.getAttribute('aria-describedby')).toBe('reason-hint reason-remaining');
        area.value = 'spam';
        area.dispatchEvent(new Event('input'));
        expect(output.textContent).toBe('496 characters left');
    });

    it('cleans the step-up code of admin money and rank forms', () => {
        mount('<form method="post" action="/admin/payments/orders/7kq2m9xd4hpazr1c/refund"><input name="code" maxlength="32" inputmode="numeric" autocomplete="one-time-code"><button type="submit">[ refund ]</button></form>');
        bindAdminForms(document);
        const code = need('input[name=code]', HTMLInputElement);
        code.value = ' 123 456 ';
        code.dispatchEvent(new Event('input'));
        expect(code.value).toBe('123456');
    });

    it('blocks a second submission of the same moderation form', () => {
        mount('<form method="post" action="/admin/pastes/Ab3dE5gH9jK1/hide"><input name="reason" value="spam"><button type="submit">[ hide ]</button></form>');
        bindAdminForms(document);
        const form = need('form', HTMLFormElement);
        const sent: number[] = [];
        form.addEventListener('submit', (event) => {
            if (!event.defaultPrevented) {
                sent.push(1);
            }
            event.preventDefault();
        });
        form.requestSubmit();
        form.requestSubmit();
        expect(sent).toEqual([1]);
    });
});
