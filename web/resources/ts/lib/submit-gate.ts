import { defaultSubmitter } from './dom';

export interface Preparer {
    readonly order: number;
    ready(): boolean;
    prepare(): Promise<boolean>;
    apply(): boolean;
    reset(): void;
}

export interface SubmitGate {
    addPreparer(preparer: Preparer): void;
    onCommit(listener: () => void): void;
    busy(): boolean;
}

const RESUBMIT_BLOCK_MS = 10_000;

function nextTask(): Promise<void> {
    return new Promise((resolve) => {
        setTimeout(resolve, 0);
    });
}

class Gate implements SubmitGate {
    private readonly preparers: Preparer[] = [];
    private readonly commitListeners: (() => void)[] = [];
    private passing = false;
    private running = false;
    private committedAt: number | null = null;

    constructor(private readonly form: HTMLFormElement) {
        form.addEventListener('submit', (event) => {
            this.handle(event);
        });
        addEventListener('pageshow', (event) => {
            if (event.persisted) {
                this.committedAt = null;
                this.running = false;
                for (const preparer of this.preparers) {
                    preparer.reset();
                }
            }
        });
    }

    addPreparer(preparer: Preparer): void {
        this.preparers.push(preparer);
        this.preparers.sort((a, b) => a.order - b.order);
    }

    onCommit(listener: () => void): void {
        this.commitListeners.push(listener);
    }

    busy(): boolean {
        return this.running;
    }

    private handle(event: SubmitEvent): void {
        if (event.defaultPrevented) {
            return;
        }
        if (this.passing) {
            this.commit(event);
            return;
        }
        if (this.running || (this.committedAt !== null && Date.now() - this.committedAt < RESUBMIT_BLOCK_MS)) {
            event.preventDefault();
            return;
        }
        if (this.preparers.every((preparer) => preparer.ready())) {
            this.commit(event);
            return;
        }
        event.preventDefault();
        const submitter = event.submitter;
        void this.run(submitter instanceof HTMLButtonElement || submitter instanceof HTMLInputElement ? submitter : null);
    }

    private async run(submitter: HTMLButtonElement | HTMLInputElement | null): Promise<void> {
        this.running = true;
        let proceed = true;
        try {
            for (const preparer of this.preparers) {
                if (!(await preparer.prepare())) {
                    proceed = false;
                    break;
                }
            }
            if (proceed) {
                await nextTask();
            }
        } catch {
            proceed = false;
        } finally {
            this.running = false;
        }
        if (!proceed) {
            return;
        }
        const button = submitter !== null && submitter.form === this.form && !submitter.disabled ? submitter : defaultSubmitter(this.form);
        this.passing = true;
        try {
            if (button === null) {
                this.form.requestSubmit();
            } else {
                this.form.requestSubmit(button);
            }
        } finally {
            this.passing = false;
        }
    }

    private commit(event: SubmitEvent): void {
        for (const preparer of this.preparers) {
            if (!preparer.apply()) {
                event.preventDefault();
                return;
            }
        }
        this.committedAt = Date.now();
        for (const listener of this.commitListeners) {
            listener();
        }
    }
}

const gates = new WeakMap<HTMLFormElement, Gate>();

export function gateFor(form: HTMLFormElement): SubmitGate {
    let gate = gates.get(form);
    if (gate === undefined) {
        gate = new Gate(form);
        gates.set(form, gate);
    }
    return gate;
}
