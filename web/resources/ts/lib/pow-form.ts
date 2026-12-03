import { field, linkButton, query } from './dom';
import { t } from './i18n';
import { isPowScope, parseChallenge, POW_LIFETIME_SECONDS, type Challenge, type PowScope } from './pow-challenge';
import { gateFor, type Preparer } from './submit-gate';
import { trustedScriptUrl } from './trusted-types';

export type PowState = 'idle' | 'solving' | 'refreshing' | 'solved' | 'stopped' | 'failed' | 'unavailable';

export interface WorkerLike {
    postMessage(message: unknown): void;
    terminate(): void;
    addEventListener(type: 'message' | 'error' | 'messageerror', listener: (event: Event) => void): void;
}

export interface PowEnvironment {
    readonly now: () => number;
    readonly pageStartedAt: () => number;
    readonly createWorker: (url: string) => WorkerLike;
    readonly fetchChallenge: (scope: PowScope) => Promise<Challenge | null>;
}

interface Held {
    readonly challenge: Challenge;
    readonly obtainedAt: number;
}

const REFRESH_BEFORE_SECONDS = 60;
const SUBMIT_MARGIN_SECONDS = 10;
export const MAX_REFRESHES = 20;
const FETCH_TIMEOUT_MS = 10_000;
const MAX_RESPONSE_CHARS = 4096;
const ACTIVITY_THROTTLE_MS = 15_000;
const REFRESHABLE: ReadonlySet<PowScope> = new Set<PowScope>(['paste', 'report', 'register']);
const NONCE_PATTERN = /^(0|[1-9][0-9]{0,19})$/;
const U64_MAX = 18446744073709551615n;

export async function fetchChallenge(scope: PowScope): Promise<Challenge | null> {
    try {
        const response = await fetch(`/api/v1/pow/challenge?scope=${scope}`, {
            method: 'GET',
            credentials: 'omit',
            cache: 'no-store',
            redirect: 'error',
            referrerPolicy: 'no-referrer',
            headers: { Accept: 'application/json' },
            signal: AbortSignal.timeout(FETCH_TIMEOUT_MS),
        });
        const type = response.headers.get('content-type') ?? '';
        if (!response.ok || !type.startsWith('application/json')) {
            return null;
        }
        const text = await response.text();
        if (text.length > MAX_RESPONSE_CHARS) {
            return null;
        }
        const body: unknown = JSON.parse(text);
        if (typeof body !== 'object' || body === null) {
            return null;
        }
        const raw: unknown = Reflect.get(body, 'challenge');
        const bits: unknown = Reflect.get(body, 'bits');
        const challenge = typeof raw === 'string' ? parseChallenge(raw) : null;
        if (challenge === null || challenge.scope !== scope || (typeof bits === 'number' && bits !== challenge.bits)) {
            return null;
        }
        return challenge;
    } catch {
        return null;
    }
}

export const browserEnvironment: PowEnvironment = {
    now: () => Date.now(),
    pageStartedAt: () => (typeof performance === 'object' && performance.timeOrigin > 0 ? performance.timeOrigin : Date.now()),
    createWorker: (url) => {
        const options: WorkerOptions = { type: 'module', name: 'doxland-pow' };
        const created: unknown = Reflect.construct(Worker, [trustedScriptUrl(url), options]);
        if (!(created instanceof Worker)) {
            throw new TypeError('worker unavailable');
        }
        return created;
    },
    fetchChallenge,
};

export function isValidNonce(nonce: string): boolean {
    return NONCE_PATTERN.test(nonce) && BigInt(nonce) <= U64_MAX;
}

export class PowController implements Preparer {
    readonly order = 0;
    private stateValue: PowState = 'idle';
    private pending: Challenge | null = null;
    private held: Held | null = null;
    private nonce: string | null = null;
    private worker: WorkerLike | null = null;
    private refreshes = 0;
    private waiting = false;
    private waiters: (() => void)[] = [];
    private generation = 0;
    private lastActivity = 0;
    private readonly skipButton: HTMLButtonElement;
    private readonly restartButton: HTMLButtonElement;

    constructor(
        private readonly scope: PowScope,
        private readonly workerUrl: string,
        private readonly challengeInput: HTMLInputElement,
        private readonly nonceInput: HTMLInputElement,
        private readonly status: HTMLElement | null,
        private readonly env: PowEnvironment,
    ) {
        this.skipButton = linkButton(t('newCheckSkip'), () => {
            this.stop();
        });
        this.restartButton = linkButton(t('newCheckRetry'), () => {
            this.restart();
        });
    }

    get state(): PowState {
        return this.stateValue;
    }

    get solution(): { challenge: string; nonce: string } | null {
        return this.held !== null && this.nonce !== null ? { challenge: this.held.challenge.raw, nonce: this.nonce } : null;
    }

    arm(challenge: Challenge | null): void {
        this.pending = challenge;
        this.stateValue = 'idle';
        this.render();
    }

    begin(): void {
        if (this.stateValue !== 'idle') {
            return;
        }
        const challenge = this.pending;
        this.pending = null;
        if (challenge === null) {
            this.stateValue = 'unavailable';
            void this.refresh();
            return;
        }
        this.hold({ challenge, obtainedAt: Math.min(this.env.pageStartedAt(), this.env.now()) });
    }

    remaining(): number {
        if (this.held === null) {
            return 0;
        }
        return POW_LIFETIME_SECONDS - (this.env.now() - this.held.obtainedAt) / 1000;
    }

    ready(): boolean {
        switch (this.stateValue) {
            case 'solved':
                return this.remaining() > SUBMIT_MARGIN_SECONDS;
            case 'stopped':
            case 'failed':
            case 'unavailable':
                return true;
            case 'idle':
            case 'solving':
            case 'refreshing':
                return false;
        }
    }

    async prepare(): Promise<boolean> {
        this.begin();
        if (this.ready()) {
            return true;
        }
        if (this.stateValue === 'solved') {
            this.clearFields();
            void this.refresh();
        }
        if (this.ready()) {
            return true;
        }
        this.waiting = true;
        this.render();
        await new Promise<void>((resolve) => {
            this.waiters.push(resolve);
        });
        return true;
    }

    apply(): boolean {
        const solution = this.stateValue === 'solved' && this.remaining() > SUBMIT_MARGIN_SECONDS ? this.solution : null;
        this.challengeInput.value = solution?.challenge ?? '';
        this.nonceInput.value = solution?.nonce ?? '';
        return true;
    }

    reset(): void {
        this.activity(true);
    }

    activity(force = false): void {
        this.begin();
        const now = this.env.now();
        if (!force && now - this.lastActivity < ACTIVITY_THROTTLE_MS) {
            return;
        }
        this.lastActivity = now;
        if (this.stateValue === 'solved' && this.remaining() < REFRESH_BEFORE_SECONDS) {
            void this.refresh();
        }
    }

    stop(): void {
        this.generation += 1;
        this.terminate();
        this.clearFields();
        this.settle('stopped');
    }

    restart(): void {
        if (this.held !== null && this.remaining() > REFRESH_BEFORE_SECONDS) {
            this.solve();
            return;
        }
        this.refreshes = Math.min(this.refreshes, MAX_REFRESHES - 1);
        void this.refresh();
    }

    private hold(held: Held): void {
        this.held = held;
        this.nonce = null;
        this.clearFields();
        if (this.remaining() < REFRESH_BEFORE_SECONDS && REFRESHABLE.has(this.scope)) {
            void this.refresh();
            return;
        }
        if (this.remaining() <= SUBMIT_MARGIN_SECONDS) {
            this.settle('unavailable');
            return;
        }
        this.solve();
    }

    private async refresh(): Promise<void> {
        if (this.stateValue === 'refreshing') {
            return;
        }
        if (!REFRESHABLE.has(this.scope) || this.refreshes >= MAX_REFRESHES) {
            if (this.stateValue === 'solved' && this.remaining() > SUBMIT_MARGIN_SECONDS) {
                return;
            }
            this.generation += 1;
            this.terminate();
            this.clearFields();
            this.settle('unavailable');
            return;
        }
        this.refreshes += 1;
        this.generation += 1;
        const generation = this.generation;
        this.terminate();
        this.stateValue = 'refreshing';
        this.render();
        const challenge = await this.env.fetchChallenge(this.scope);
        if (generation !== this.generation) {
            return;
        }
        if (challenge === null) {
            this.held = null;
            this.nonce = null;
            this.clearFields();
            this.settle('unavailable');
            return;
        }
        this.stateValue = 'solving';
        this.hold({ challenge, obtainedAt: this.env.now() });
    }

    private solve(): void {
        const held = this.held;
        if (held === null) {
            this.settle('unavailable');
            return;
        }
        this.terminate();
        this.generation += 1;
        const generation = this.generation;
        this.nonce = null;
        let worker: WorkerLike;
        try {
            worker = this.env.createWorker(this.workerUrl);
        } catch {
            this.settle('unavailable');
            return;
        }
        this.worker = worker;
        this.stateValue = 'solving';
        worker.addEventListener('message', (event) => {
            if (event instanceof MessageEvent) {
                this.receive(generation, event.data);
            }
        });
        worker.addEventListener('error', () => {
            this.fail(generation);
        });
        worker.addEventListener('messageerror', () => {
            this.fail(generation);
        });
        worker.postMessage({ type: 'solve', challenge: held.challenge.raw, bits: held.challenge.bits });
        this.render();
    }

    private receive(generation: number, data: unknown): void {
        if (generation !== this.generation || typeof data !== 'object' || data === null) {
            return;
        }
        const type: unknown = Reflect.get(data, 'type');
        if (type === 'progress') {
            return;
        }
        if (type === 'solved') {
            const nonce: unknown = Reflect.get(data, 'nonce');
            if (typeof nonce !== 'string' || !isValidNonce(nonce) || this.held === null) {
                this.fail(generation);
                return;
            }
            this.terminate();
            this.nonce = nonce;
            this.challengeInput.value = this.held.challenge.raw;
            this.nonceInput.value = nonce;
            this.settle('solved');
            return;
        }
        this.fail(generation);
    }

    private fail(generation: number): void {
        if (generation !== this.generation) {
            return;
        }
        this.generation += 1;
        this.terminate();
        this.clearFields();
        this.settle('failed');
    }

    private terminate(): void {
        this.worker?.terminate();
        this.worker = null;
    }

    private clearFields(): void {
        this.challengeInput.value = '';
        this.nonceInput.value = '';
    }

    private settle(state: PowState): void {
        this.stateValue = state;
        this.waiting = false;
        const waiters = this.waiters;
        this.waiters = [];
        this.render();
        for (const resolve of waiters) {
            resolve();
        }
    }

    private render(): void {
        if (this.status === null) {
            return;
        }
        this.status.setAttribute('aria-busy', this.stateValue === 'solving' || this.stateValue === 'refreshing' ? 'true' : 'false');
        switch (this.stateValue) {
            case 'idle':
                this.status.replaceChildren();
                break;
            case 'solving':
            case 'refreshing':
                if (this.waiting) {
                    this.status.replaceChildren(t('newCheckWaiting'), ' ', this.skipButton);
                } else {
                    this.status.replaceChildren(t('newCheckRunning'));
                }
                break;
            case 'solved':
                this.status.replaceChildren(t('newCheckReady'));
                break;
            case 'stopped':
            case 'failed':
            case 'unavailable':
                if (this.held !== null || REFRESHABLE.has(this.scope)) {
                    this.status.replaceChildren(t('newCheckFailed'), ' ', this.restartButton);
                } else {
                    this.status.replaceChildren(t('newCheckFailed'));
                }
                break;
        }
    }
}

const controllers = new WeakMap<HTMLFormElement, PowController>();

export function bindPowForm(form: HTMLFormElement, env: PowEnvironment = browserEnvironment, signal: AbortSignal | null = null): PowController | null {
    const existing = controllers.get(form);
    if (existing !== undefined) {
        return existing;
    }
    const scope = form.dataset['powScope'] ?? '';
    const workerUrl = form.dataset['powWorker'] ?? '';
    const challengeInput = field(form, 'pow_challenge', HTMLInputElement);
    const nonceInput = field(form, 'pow_nonce', HTMLInputElement);
    if (!isPowScope(scope) || workerUrl === '' || challengeInput === null || nonceInput === null) {
        return null;
    }
    const status = query(form, '[data-pow-status]', HTMLElement);
    const controller = new PowController(scope, workerUrl, challengeInput, nonceInput, status, env);
    controllers.set(form, controller);
    gateFor(form).addPreparer(controller);
    const onActivity = (): void => {
        controller.activity();
    };
    form.addEventListener('input', onActivity);
    form.addEventListener('focusin', onActivity);
    document.addEventListener(
        'visibilitychange',
        () => {
            if (document.visibilityState === 'visible') {
                controller.activity(true);
            }
        },
        signal === null ? {} : { signal },
    );
    signal?.addEventListener(
        'abort',
        () => {
            controller.stop();
            controllers.delete(form);
        },
        { once: true },
    );
    const raw = form.dataset['powChallenge'] ?? '';
    const challenge = parseChallenge(raw);
    controller.arm(challenge !== null && challenge.scope === scope ? challenge : null);
    if (form.contains(form.ownerDocument.activeElement)) {
        controller.activity();
    }
    return controller;
}

export function bindPowForms(root: ParentNode, env: PowEnvironment = browserEnvironment, signal: AbortSignal | null = null): PowController[] {
    const out: PowController[] = [];
    for (const form of root.querySelectorAll('form[data-pow-scope]')) {
        if (form instanceof HTMLFormElement) {
            const controller = bindPowForm(form, env, signal);
            if (controller !== null) {
                out.push(controller);
            }
        }
    }
    return out;
}
