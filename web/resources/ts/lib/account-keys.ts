import { codePoints, passwordProblem, describeProblem } from './account';
import { field, query } from './dom';
import { cryptoAvailable, failureOfTask, startTask, type WorkerFactory } from './e2e-client';
import type { TaskFailure } from './e2e-protocol';
import { t } from './i18n';
import { readMe } from './islands';
import { readKeyring, withWrap } from './keyring';
import { gateFor, type Preparer } from './submit-gate';

export type AccountForm = 'login' | 'register' | 'reauth' | 'password';

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const MAX_PASSWORD_CHARS = 1024;
const bound = new WeakSet<HTMLFormElement>();

interface Prepared {
    readonly key: string;
    readonly values: Readonly<Record<string, string>>;
}

function isForm(value: string | undefined): value is AccountForm {
    return value === 'login' || value === 'register' || value === 'reauth' || value === 'password';
}

function hidden(form: HTMLFormElement, name: string): HTMLInputElement | null {
    const input = field(form, name, HTMLInputElement);
    return input !== null && input.type === 'hidden' ? input : null;
}

function passwordInput(form: HTMLFormElement, role: string): HTMLInputElement | null {
    const selector = role === '' ? 'input[type=password][data-account-password=""]' : `input[type=password][data-account-password="${role}"]`;
    const input = query(form, selector, HTMLInputElement);
    return input !== null && (input.name === '' || input.name === 'password') ? input : null;
}

export class AccountKeysController implements Preparer {
    readonly order = 10;
    private prepared: Prepared | null = null;
    private readonly legacy: boolean;
    private readonly status: HTMLElement | null;

    constructor(
        private readonly form: HTMLFormElement,
        private readonly kind: AccountForm,
        private readonly worker: WorkerFactory,
    ) {
        this.legacy = hidden(form, 'legacy_upgrade')?.value === '1';
        this.status = query(form, '[data-account-status]', HTMLElement);
        for (const type of ['input', 'change']) {
            form.addEventListener(type, () => {
                this.prepared = null;
            });
        }
    }

    private username(): string {
        if (this.kind === 'login' || this.kind === 'register') {
            return field(this.form, 'username', HTMLInputElement)?.value.trim() ?? '';
        }
        return readMe()?.username ?? '';
    }

    private user(): string | null {
        const value = hidden(this.form, 'user_id')?.value ?? '';
        return UUID.test(value) ? value : null;
    }

    private fingerprint(): string {
        return JSON.stringify([this.username(), ...['', 'current', 'new', 'repeat'].map((role) => passwordInput(this.form, role)?.value ?? '')]);
    }

    private say(text: string, error = false): void {
        if (this.status !== null) {
            this.status.textContent = error ? `[!] ${text}` : text;
        }
    }

    ready(): boolean {
        return this.prepared !== null && this.prepared.key === this.fingerprint();
    }

    private checkNew(): string | null {
        const next = passwordInput(this.form, 'new');
        const repeat = passwordInput(this.form, 'repeat');
        if (next === null) {
            return null;
        }
        const problem = passwordProblem(next.value, this.username());
        if (problem !== null) {
            next.focus();
            return describeProblem(problem);
        }
        if (repeat !== null && repeat.value !== next.value) {
            repeat.focus();
            return t('passwordMismatch');
        }
        return null;
    }

    private failure(failure: TaskFailure | null): string {
        if (failure === null) {
            return t('authStopped');
        }
        if (failure.error === 'bad_input' && failure.field === 'username') {
            return t('authUsername');
        }
        if (failure.error === 'no_memory') {
            return t('e2eNoMemory');
        }
        if (failure.error === 'unavailable') {
            return t('authNeedsBrowser');
        }
        return this.kind === 'password' && failure.error === 'failed' ? t('authCurrentWrong') : t('authFailed');
    }

    async prepare(): Promise<boolean> {
        if (this.ready()) {
            return true;
        }
        const key = this.fingerprint();
        const username = this.username();
        const primary = passwordInput(this.form, this.kind === 'password' ? 'current' : this.kind === 'register' ? 'new' : '');
        if (username === '' || primary === null || primary.value === '' || codePoints(primary.value) > MAX_PASSWORD_CHARS) {
            this.say(t('authMissing'), true);
            primary?.focus();
            return false;
        }
        const problem = this.checkNew();
        if (problem !== null) {
            this.say(problem, true);
            return false;
        }
        this.say(t('authDeriving'));
        try {
            const values = await this.derive(username, primary.value);
            if (values === null) {
                return false;
            }
            if (this.fingerprint() !== key) {
                this.say('');
                return false;
            }
            this.prepared = { key, values };
            return true;
        } catch (error) {
            this.say(this.failure(failureOfTask(error)), true);
            return false;
        }
    }

    private async derive(username: string, password: string): Promise<Readonly<Record<string, string>> | null> {
        if (this.kind === 'password') {
            const island = readKeyring();
            const keyring = island === null ? null : await withWrap(island);
            const next = passwordInput(this.form, 'new')?.value ?? '';
            if (keyring === null || keyring.wrap === null) {
                this.say(t('authReload'), true);
                return null;
            }
            const result = await startTask(this.worker, { type: 'account_rekey', username, current: password, next, user: keyring.user, wrap: keyring.wrap }, 'rekeyed').result;
            return { current_password_proof: result.current, new_password_proof: result.next, vault_wrap: result.wrap };
        }
        if (this.kind === 'register' || this.legacy) {
            const user = this.user();
            if (user === null) {
                this.say(t('authReload'), true);
                return null;
            }
            const result = await startTask(this.worker, { type: 'account_wrap', username, password, user }, 'wrapped').result;
            return { password_proof: result.proof, vault_wrap: result.wrap };
        }
        const result = await startTask(this.worker, { type: 'account', username, password, keep: true }, 'proof').result;
        return { password_proof: result.proof };
    }

    apply(): boolean {
        const prepared = this.prepared;
        if (prepared === null || prepared.key !== this.fingerprint()) {
            return false;
        }
        for (const [name, value] of Object.entries(prepared.values)) {
            const input = hidden(this.form, name);
            if (input === null) {
                return false;
            }
            input.value = value;
        }
        const primary = passwordInput(this.form, '');
        if (this.legacy && primary !== null) {
            primary.name = 'password';
        }
        for (const input of this.form.querySelectorAll('input[type=password][data-account-password]')) {
            if (input instanceof HTMLInputElement && input.name === '') {
                input.value = '';
            }
        }
        this.prepared = null;
        this.say(t('authSending'));
        return true;
    }

    reset(): void {
        for (const name of ['password_proof', 'current_password_proof', 'new_password_proof', 'vault_wrap']) {
            const input = hidden(this.form, name);
            if (input !== null) {
                input.value = '';
            }
        }
        const primary = passwordInput(this.form, '');
        if (primary !== null && this.legacy) {
            primary.removeAttribute('name');
            primary.value = '';
        }
        this.prepared = null;
        this.say('');
    }
}

export function bindAccountKeys(root: ParentNode, worker: WorkerFactory): AccountKeysController[] {
    const out: AccountKeysController[] = [];
    for (const form of root.querySelectorAll('form[data-account-keys]')) {
        if (!(form instanceof HTMLFormElement) || bound.has(form)) {
            continue;
        }
        const kind = form.dataset['accountKeys'];
        if (!isForm(kind)) {
            continue;
        }
        bound.add(form);
        const submit = query(form, 'button[data-account-submit]', HTMLButtonElement);
        const status = query(form, '[data-account-status]', HTMLElement);
        if (!cryptoAvailable()) {
            if (status !== null) {
                status.textContent = `[!] ${t('authNeedsBrowser')}`;
            }
            continue;
        }
        const controller = new AccountKeysController(form, kind, worker);
        gateFor(form).addPreparer(controller);
        if (submit !== null) {
            submit.hidden = false;
        }
        out.push(controller);
    }
    return out;
}
